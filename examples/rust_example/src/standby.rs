//! Cooperative ownership using the allocation's Nomad Task API, independent of Driver Hub.
//! A permit belongs to one active generation. It is never reused by its successor.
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

const REQUEST_TIMEOUT: Duration = Duration::from_secs(1);
const RENEW: Duration = Duration::from_secs(2);
// Less than the 10s server TTL. Measure from request START, never response receipt.
const LOCAL_BUDGET: Duration = Duration::from_secs(7);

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

    async fn request(&self, operation: &str, lock: Value) -> Result<Option<Uuid>, &'static str> {
        let mut url = url::Url::parse(&format!(
            "http://localhost/v1/var/{}?lock-{operation}",
            self.path
        ))
        .map_err(|_| "invalid lock path")?;
        url.query_pairs_mut()
            .append_pair("namespace", &self.namespace);
        let response = self
            .client
            .put(url)
            .bearer_auth(&self.token)
            .json(&json!({"Path":self.path, "Namespace":self.namespace, "Lock":lock}))
            .send()
            .await
            .map_err(|_| "Nomad lock service unreachable")?;
        if response.status() == StatusCode::CONFLICT {
            return Ok(None);
        }
        if response.status() != StatusCode::OK {
            return Err("Nomad rejected lock request; check workload ACL");
        }
        if operation == "release" {
            return Ok(None);
        }
        let body: Value = response
            .json()
            .await
            .map_err(|_| "invalid Nomad lock response")?;
        if body["Path"] != self.path || body["Namespace"] != self.namespace {
            return Err("unexpected Nomad lock identity");
        }
        let id = body["Lock"]["ID"]
            .as_str()
            .and_then(|s| Uuid::parse_str(s).ok())
            .filter(|id| !id.is_nil())
            .ok_or("missing Nomad lock ID")?;
        Ok(Some(id))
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
        while !stop.is_cancelled() {
            let started = Instant::now();
            let acquired = self
                .request("acquire", json!({"TTL":"10s","LockDelay":"10s"}))
                .await;
            passive_ready(matches!(acquired, Ok(None)) && !stop.is_cancelled());
            if let Ok(Some(id)) = acquired
                && stop.is_cancelled()
            {
                let _ = self.request("release", json!({"ID":id})).await;
                break;
            }
            if let Ok(Some(id)) = acquired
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
                        let reply = self.request("renew", json!({"ID":id})).await;
                        let mut until = deadline.write().expect("permit lock");
                        let now = Instant::now();
                        if !matches!(reply, Ok(Some(returned)) if returned == id)
                            || !until.is_some_and(|end| now < end)
                            || now >= sent + LOCAL_BUDGET
                        {
                            break;
                        }
                        *until = Some(sent + LOCAL_BUDGET);
                    }
                };
                let (clean, completed) = tokio::select! { biased;
                    _ = stop.cancelled() => (true, None),
                    _ = renew => (false, None),
                    result = &mut work => (true, Some(result)),
                };
                *deadline.write().expect("permit lock") = None;
                generation.cancel();
                // No release until every active task and the WebSocket writer have exited.
                let result = match completed {
                    Some(result) => result,
                    None => work.await,
                };
                if clean && result.is_ok() {
                    let _ = self.request("release", json!({"ID":id})).await;
                }
                tracing::info!("passive: active session drained");
                result?;
            } else if let Err(reason) = acquired {
                tracing::warn!(reason, "passive: cannot establish ownership");
            }
            tokio::select! {
                _ = stop.cancelled() => break,
                _ = sleep(Duration::from_secs(1)) => {}
            }
        }
        Ok(())
    }
}
