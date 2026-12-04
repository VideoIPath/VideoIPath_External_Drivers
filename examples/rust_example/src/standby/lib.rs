//! Cooperative ownership using the allocation's Nomad Task API, independent of Driver Hub.
//! A permit belongs to one active generation. It is never reused by its successor.
//! Run device and VideoIPath sessions only inside [`Election::run`]'s active
//! callback. Check [`Permit::valid`] immediately before each external write;
//! on cancellation close sessions and drain work before the callback returns.
use reqwest::{Client, StatusCode};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::{Arc, RwLock},
    time::Duration,
};
use tokio::time::{Instant, sleep};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const REQUEST_TIMEOUT: Duration = Duration::from_millis(750);
const RENEW: Duration = Duration::from_millis(400);
// Authority starts at request SEND. A contender waits longer than this from
// RECEIVING the conflicting revision, then must still win a CAS on that revision.
const LOCAL_BUDGET: Duration = Duration::from_millis(1400);
const OBSERVATION: Duration = Duration::from_secs(2);

enum Cas {
    Written(u64),
    Conflict(u64),
}

#[derive(Clone)]
pub struct Permit(Option<Arc<RwLock<Option<Instant>>>>);

impl Permit {
    /// Only for a deployment explicitly configured to run without an election.
    pub fn standalone() -> Self {
        Self(None)
    }

    pub fn valid(&self) -> bool {
        self.0.as_ref().is_none_or(|deadline| {
            deadline
                .read()
                .expect("permit lock")
                .is_some_and(|end| Instant::now() < end)
        })
    }
}

pub struct Election {
    client: Client,
    path: String,
    namespace: String,
    token: String,
}

impl Election {
    pub fn environment(node: Uuid) -> Result<Self, &'static str> {
        let secrets =
            std::env::var_os("NOMAD_SECRETS_DIR").ok_or("standby requires Nomad Task API")?;
        let token = std::env::var("NOMAD_TOKEN")
            .ok()
            .filter(|s| !s.is_empty())
            .ok_or("standby requires a Nomad workload identity")?;
        let namespace = std::env::var("NOMAD_NAMESPACE").map_err(|_| "missing Nomad namespace")?;
        let client = Client::builder()
            .unix_socket(PathBuf::from(secrets).join("api.sock"))
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(REQUEST_TIMEOUT)
            .build()
            .map_err(|_| "could not initialize Nomad client")?;
        Ok(Self {
            client,
            namespace,
            token,
            path: format!("driver-standby/{node}"),
        })
    }

    async fn heartbeat(&self, expected: u64) -> Result<Cas, &'static str> {
        // Even consecutive writes by the same process must advance ModifyIndex.
        let pulse = Uuid::new_v4().to_string();
        let mut url = url::Url::parse(&format!("http://localhost/v1/var/{}", self.path))
            .map_err(|_| "invalid Nomad heartbeat path")?;
        url.query_pairs_mut()
            .append_pair("namespace", &self.namespace)
            .append_pair("cas", &expected.to_string());
        let response = self
            .client
            .put(url)
            .bearer_auth(&self.token)
            .json(&json!({"Path":self.path, "Namespace":self.namespace, "Items":{"pulse":pulse}}))
            .send()
            .await
            .map_err(|_| "Nomad heartbeat service unreachable or timed out")?;
        let status = response.status();
        if !matches!(status, StatusCode::OK | StatusCode::CONFLICT) {
            tracing::warn!(status = status.as_u16(), "Nomad rejected heartbeat CAS");
            return Err("Nomad rejected heartbeat CAS");
        }
        let body: Value = response
            .json()
            .await
            .map_err(|_| "invalid Nomad heartbeat response")?;
        if body["Path"] != self.path || body["Namespace"] != self.namespace {
            return Err("unexpected Nomad heartbeat identity");
        }
        let index = body["ModifyIndex"]
            .as_u64()
            .ok_or("missing Nomad heartbeat revision")?;
        if status == StatusCode::CONFLICT {
            // Write-only ACLs can see conflict metadata, but not variable items.
            return Ok(Cas::Conflict(index));
        }
        if index <= expected || body["Items"]["pulse"] != pulse {
            return Err("unconfirmed Nomad heartbeat write");
        }
        Ok(Cas::Written(index))
    }

    pub async fn run<F, Fut>(
        &self,
        stop: CancellationToken,
        passive_ready: impl Fn(bool),
        active: F,
    ) -> Result<(), &'static str>
    where
        F: Fn(CancellationToken, Permit) -> Fut,
        Fut: Future<Output = Result<(), &'static str>>,
    {
        let mut expected = 0; // Create-only; never blindly overwrite an existing owner.
        while !stop.is_cancelled() {
            let started = Instant::now();
            let acquired = self.heartbeat(expected).await;
            passive_ready(matches!(acquired, Ok(Cas::Conflict(_))) && !stop.is_cancelled());
            // On ambiguity, discard the observation. A new generation starts from zero.
            expected = 0;
            if let Ok(Cas::Written(mut index)) = acquired
                && started.elapsed() < LOCAL_BUDGET
                && !stop.is_cancelled()
            {
                let deadline = Arc::new(RwLock::new(Some(started + LOCAL_BUDGET)));
                let permit = Permit(Some(deadline.clone()));
                let generation = stop.child_token();
                let work = active(generation.clone(), permit.clone());
                tokio::pin!(work);
                tracing::info!("active: Nomad lease acquired");
                let renew = async {
                    loop {
                        sleep(RENEW).await;
                        if !permit.valid() {
                            break;
                        }
                        let sent = Instant::now();
                        let reply = self.heartbeat(index).await;
                        let Ok(Cas::Written(next)) = reply else {
                            tracing::warn!("unconfirmed heartbeat; relinquishing ownership");
                            break;
                        };
                        let mut until = deadline.write().expect("permit lock");
                        let now = Instant::now();
                        if !until.is_some_and(|end| now < end) || now >= sent + LOCAL_BUDGET {
                            break;
                        }
                        index = next;
                        *until = Some(sent + LOCAL_BUDGET);
                    }
                };
                let completed = tokio::select! { biased;
                    _ = stop.cancelled() => None,
                    _ = renew => None,
                    result = &mut work => Some(result),
                };
                *deadline.write().expect("permit lock") = None;
                generation.cancel();
                // Leave the last revision in place. A late or crashed process must
                // never clear the record belonging to a newer owner.
                let result = match completed {
                    Some(result) => result,
                    None => work.await,
                };
                tracing::info!("passive: active session drained");
                result?;
            } else if let Ok(Cas::Conflict(index)) = acquired {
                expected = index;
            } else if let Err(reason) = acquired {
                tracing::warn!(reason, "passive: cannot establish ownership");
            }
            tokio::select! {
                _ = stop.cancelled() => break,
                _ = sleep(OBSERVATION) => {}
            }
        }
        Ok(())
    }
}
