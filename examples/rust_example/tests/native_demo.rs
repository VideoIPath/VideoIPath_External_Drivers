//! Local native composition evidence, not acceptance by a VideoIPath release.
#![cfg(target_os = "linux")]
#![allow(clippy::result_large_err)] // Tungstenite's handshake callback signature.

use futures_util::{SinkExt, StreamExt};
use rcgen::{
    BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};
use rust_example::registry::validate_structure;
use rustls::{ServerConfig, pki_types::PrivatePkcs8KeyDer};
use serde_json::{Value, json};
use std::{
    future::Future,
    os::unix::fs::PermissionsExt,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_rustls::{TlsAcceptor, server::TlsStream};
use tokio_tungstenite::{
    WebSocketStream, accept_hdr_async,
    tungstenite::{
        Message,
        handshake::server::{Request, Response},
    },
};

const BIN: &str = env!("CARGO_BIN_EXE_rust-example");
const TOKEN: &str = "native-demo-only-$-synthetic-bearer";
const PAYLOAD: &str = "synthetic-request-payload-never-log";
const NODE: &str = "afe3cf0d-d906-4a89-a495-5f6a989a16c1";
type Socket = WebSocketStream<TlsStream<TcpStream>>;

async fn bounded<T>(label: &str, future: impl Future<Output = T>) -> T {
    timeout(Duration::from_secs(5), future)
        .await
        .unwrap_or_else(|_| panic!("timed out: {label}"))
}

/// Own and reap the actual driver, including on assertion failure or timeout.
struct Process {
    child: Child,
    log: tempfile::NamedTempFile,
}
impl Process {
    fn spawn(command: &mut Command, directory: &std::path::Path) -> Self {
        let log = tempfile::NamedTempFile::new_in(directory).unwrap();
        let child = command
            .stdin(Stdio::null())
            .stdout(log.as_file().try_clone().unwrap())
            .stderr(log.as_file().try_clone().unwrap())
            .spawn()
            .unwrap();
        Self { child, log }
    }

    async fn terminate(&mut self) {
        assert!(
            self.child.try_wait().unwrap().is_none(),
            "driver exited prematurely"
        );
        // Only signal the owned PID; no shell or process-name matching.
        assert!(
            Command::new("kill")
                .args(["-TERM", "--", &self.child.id().to_string()])
                .status()
                .unwrap()
                .success()
        );
        let status = bounded("graceful driver exit", async {
            loop {
                if let Some(status) = self.child.try_wait().unwrap() {
                    break status;
                }
                tokio::task::yield_now().await;
            }
        })
        .await;
        assert!(status.success(), "SIGTERM must exit successfully");
        let log = std::fs::read_to_string(self.log.path()).unwrap();
        // Never print the captured logs even when these assertions fail.
        assert!(!log.contains(TOKEN), "bearer leaked to logs");
        assert!(!log.contains(PAYLOAD), "request payload leaked to logs");
        assert!(
            !log.contains("BEGIN PRIVATE KEY"),
            "private key leaked to logs"
        );
        assert!(log.contains("VideoIPath session established"));
        assert!(
            log.contains("TX delivered"),
            "trace logging must actually be exercised"
        );
    }
}
impl Drop for Process {
    fn drop(&mut self) {
        if !matches!(self.child.try_wait(), Ok(Some(_))) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

async fn fixture() -> (tempfile::TempDir, Command, TcpListener, TlsAcceptor) {
    let scratch = if std::path::Path::new("/tmp/opencode").is_dir() {
        "/tmp/opencode"
    } else {
        "/tmp"
    };
    let directory = tempfile::Builder::new()
        .prefix("vip-demo-")
        .permissions(std::fs::Permissions::from_mode(0o700))
        .tempdir_in(scratch)
        .unwrap();
    std::fs::create_dir(directory.path().join("locks")).unwrap();
    let mut ca_params = CertificateParams::new(Vec::<String>::new()).unwrap();
    ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let ca_key = KeyPair::generate().unwrap();
    let ca = ca_params.self_signed(&ca_key).unwrap();
    let issuer = Issuer::new(ca_params, ca_key);
    let mut leaf_params = CertificateParams::new(vec!["127.0.0.1".into()]).unwrap();
    leaf_params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let key = KeyPair::generate().unwrap();
    let leaf = leaf_params.signed_by(&key, &issuer).unwrap();
    let ca_path = directory.path().join("ca.pem");
    std::fs::write(&ca_path, ca.pem()).unwrap();
    let tls =
        ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(
                vec![leaf.der().clone()],
                PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
            )
            .unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let mut command = Command::new(BIN);
    // Inherited developer credentials and configuration never reach this child.
    command
        .arg("driver")
        .env_clear()
        .env(
            "VIDEOIPATH_URL",
            format!(
                "wss://127.0.0.1:{}/x-driver/v1",
                listener.local_addr().unwrap().port()
            ),
        )
        .env("VIDEOIPATH_TOKEN", TOKEN)
        .env("VIDEOIPATH_NODE_ID", NODE)
        .env("VIDEOIPATH_CA_BUNDLE", ca_path)
        .env("DRIVER_STATE_DIRECTORY", directory.path().join("state"))
        .env("DRIVER_LOCK_DIRECTORY", directory.path().join("locks"))
        .env("DRIVER_CONFIGURATION_ORDER", "receivers_first")
        .env("DRIVER_LOG_LEVEL", "trace")
        .env("TOKIO_WORKER_THREADS", "2")
        .env("DRIVER_RECONNECT_MIN_MS", "100")
        .env("DRIVER_RECONNECT_MAX_MS", "100")
        .env("DRIVER_SHUTDOWN_TIMEOUT_MS", "3000");
    (
        directory,
        command,
        listener,
        TlsAcceptor::from(Arc::new(tls)),
    )
}

async fn accept(listener: &TcpListener, tls: &TlsAcceptor) -> Socket {
    accept_within(listener, tls, Duration::from_secs(5)).await
}

async fn accept_within(listener: &TcpListener, tls: &TlsAcceptor, budget: Duration) -> Socket {
    timeout(budget, async {
        let (tcp, _) = listener.accept().await.unwrap();
        tcp.set_nodelay(true).unwrap();
        let stream = tls
            .accept(tcp)
            .await
            .unwrap_or_else(|_| panic!("local TLS rejected"));
        accept_hdr_async(stream, |request: &Request, response: Response| {
            assert!(
                request
                    .headers()
                    .get("authorization")
                    .is_some_and(|value| value.as_bytes() == format!("Bearer {TOKEN}").as_bytes()),
                "fixture bearer required"
            );
            assert!(
                request.uri().to_string() == format!("/x-driver/v1?node_id={NODE}"),
                "expected path and stable node identity, without credential query parameters"
            );
            Ok(response)
        })
        .await
        .unwrap_or_else(|_| panic!("WebSocket upgrade failed"))
    })
    .await
    .expect("authenticated TLS upgrade before deadline")
}

// Callers bound the whole exchange/event pair, not each successive received frame.
async fn receive(socket: &mut Socket) -> Value {
    let frame = socket
        .next()
        .await
        .expect("driver socket closed")
        .unwrap_or_else(|_| panic!("invalid WebSocket frame"));
    assert!(frame.is_text(), "expected JSON text");
    serde_json::from_str(frame.to_text().unwrap()).expect("valid JSON frame")
}

async fn exchange(socket: &mut Socket, id: u64, kind: &str, data: Value) -> Value {
    bounded("request and response", async {
        socket
            .send(Message::Text(
                json!({"message_id":id,"message_type":kind,"data":data})
                    .to_string()
                    .into(),
            ))
            .await
            .unwrap();
        let response = receive(socket).await;
        // Never skip events: an early or duplicate causal event fails this barrier.
        assert_eq!(response["message_id"], id, "response/event ordering");
        assert_eq!(response["message_type"], kind);
        response["data"].clone()
    })
    .await
}

fn changed(values: Value) -> Value {
    json!({"message_id":null,"message_type":"async_values_changed","data":{"location":null,"values":values}})
}

async fn wait_probe(address: std::net::SocketAddr, expected: u16) {
    wait_path(address, "/control", expected).await;
}

async fn wait_path(address: std::net::SocketAddr, path: &str, expected: u16) {
    bounded("control health transition", async {
        loop {
            if let Ok(mut socket) = TcpStream::connect(address).await {
                socket
                    .write_all(format!("GET {path} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes())
                    .await
                    .unwrap();
                let mut reply = String::new();
                socket.read_to_string(&mut reply).await.unwrap();
                assert!(
                    reply.ends_with("\r\n\r\n"),
                    "probe must not expose a response body"
                );
                if reply.starts_with(&format!("HTTP/1.1 {expected} ")) {
                    return;
                }
            }
            tokio::task::yield_now().await;
        }
    })
    .await;
}

// Each replica gets its own Task API socket. Closing one proxy models loss of
// Nomad connectivity without interrupting that replica's VideoIPath network.
enum RequestFault {
    DisconnectBeforeForwarding,
    Delay(Duration),
}

type NextFault = Arc<std::sync::Mutex<Option<RequestFault>>>;

async fn task_api(
    directory: &std::path::Path,
    port: u16,
) -> (tokio::task::JoinHandle<()>, NextFault) {
    let listener = tokio::net::UnixListener::bind(directory.join("api.sock")).unwrap();
    let fault = NextFault::default();
    let next = fault.clone();
    let task = tokio::spawn(async move {
        let mut clients = tokio::task::JoinSet::new();
        loop {
            tokio::select! {
                Some(_) = clients.join_next() => {}
                accepted = listener.accept() => {
                    let (socket, _) = accepted.unwrap();
                    let next = next.clone();
                    clients.spawn(async move {
                        let Ok(upstream) = TcpStream::connect(("127.0.0.1", port)).await else {
                            return;
                        };
                        let (mut requests, mut replies) = socket.into_split();
                        let (mut from_nomad, mut to_nomad) = upstream.into_split();
                        let forward = async {
                            let mut buf = [0; 8192];
                            while let Ok(n) = requests.read(&mut buf).await {
                                if n == 0 {
                                    break;
                                }
                                let fault = next.lock().unwrap().take();
                                match fault {
                                    Some(RequestFault::DisconnectBeforeForwarding) => break,
                                    Some(RequestFault::Delay(delay)) => tokio::time::sleep(delay).await,
                                    None => {}
                                }
                                if to_nomad.write_all(&buf[..n]).await.is_err() {
                                    break;
                                }
                            }
                        };
                        tokio::select! {
                            _ = forward => {}
                            _ = tokio::io::copy(&mut from_nomad, &mut replies) => {}
                        }
                    });
                }
            }
        }
    });
    (task, fault)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a local nomad binary; starts a disposable server on loopback"]
async fn standby_handoff_and_partition_without_hub() {
    let (dir, mut command, backend, tls) = fixture().await;
    let mut listeners = vec![];
    let mut ports = vec![];
    for _ in 0..6 {
        let socket = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        ports.push(socket.local_addr().unwrap());
        listeners.push(socket);
    }
    let config = dir.path().join("agent.json");
    std::fs::write(&config, json!({
        "name":"standby-test", "bind_addr":"127.0.0.1", "disable_update_check":true,
        "ports":{"http":ports[0].port(),"rpc":ports[1].port(),"serf":ports[2].port()},
        "advertise":{"http":ports[0].to_string(),"rpc":ports[1].to_string(),"serf":ports[2].to_string()},
        "server":{"enabled":true,"bootstrap_expect":1}, "data_dir":dir.path().join("nomad")
    }).to_string()).unwrap();
    drop(listeners);
    let _agent = Process::spawn(
        Command::new("nomad")
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap())
            .arg("agent")
            .arg("-config")
            .arg(config),
        dir.path(),
    );
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    let c = dir.path().join("c");
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    std::fs::create_dir(&c).unwrap();
    let (_proxy_a, fault_a) = task_api(&a, ports[0].port()).await;
    let (proxy_b, _) = task_api(&b, ports[0].port()).await;
    let _proxy_c = task_api(&c, ports[0].port()).await;
    command
        .env("DRIVER_REPLICAS", "3")
        .env("NOMAD_NAMESPACE", "default")
        .env("NOMAD_TOKEN", "local-test-identity");
    // Separate command builders use the exact same device UUID and TLS target.
    let mut other = Command::new(BIN);
    let mut third = Command::new(BIN);
    other.args(command.get_args()).env_clear();
    third.args(command.get_args()).env_clear();
    for (key, value) in command.get_envs() {
        other.env(key, value.unwrap());
        third.env(key, value.unwrap());
    }
    for (cmd, home, port) in [
        (&mut command, &a, ports[3]),
        (&mut other, &b, ports[4]),
        (&mut third, &c, ports[5]),
    ] {
        cmd.env("DRIVER_LOCK_DIRECTORY", home)
            .env("DRIVER_STATE_DIRECTORY", home)
            .env("NOMAD_SECRETS_DIR", home)
            .args(["--control-port", &port.port().to_string()]);
    }
    let mut first = Process::spawn(&mut command, dir.path());
    // Allow the new Raft server to elect a leader and install its encryption key.
    let mut ws = accept_within(&backend, &tls, Duration::from_secs(25)).await;
    let _second = Process::spawn(&mut other, dir.path());
    wait_path(ports[4], "/standby", 200).await;
    wait_probe(ports[4], 503).await;
    assert!(
        timeout(Duration::from_millis(150), backend.accept())
            .await
            .is_err()
    );
    exchange(&mut ws, 1, "get_structure", json!({})).await;
    // Verify the original session after its original permit would have expired.
    for fault in [
        RequestFault::DisconnectBeforeForwarding,
        RequestFault::Delay(Duration::from_millis(825)),
    ] {
        *fault_a.lock().unwrap() = Some(fault);
        bounded("renewal fault reached proxy", async {
            while fault_a.lock().unwrap().is_some() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        tokio::time::sleep(Duration::from_millis(1600)).await;
        let structure = exchange(&mut ws, 7, "get_structure", json!({})).await;
        validate_structure(&structure).unwrap();
    }
    first.terminate().await;
    let mut ws = accept(&backend, &tls).await;
    wait_probe(ports[4], 200).await;
    let mut returned = Process::spawn(&mut command, dir.path());
    wait_path(ports[3], "/standby", 200).await;
    // Exercise at least one renewal before isolating the owner.
    tokio::time::sleep(Duration::from_secs(3)).await;
    exchange(&mut ws, 2, "get_structure", json!({})).await;
    let partition = tokio::time::Instant::now();
    proxy_b.abort();
    let _ = proxy_b.await;
    bounded("isolated owner closes its session", async {
        loop {
            tokio::select! { biased;
                _ = backend.accept() => panic!("a successor connected before the owner disconnected"),
                frame = ws.next() => match frame {
                    Some(Ok(frame)) if !frame.is_close() => continue,
                    _ => break,
                }
            }
        }
    }).await;
    wait_probe(ports[4], 503).await;
    let mut ws = tokio::time::timeout_at(partition + Duration::from_secs(5), async {
        let mut ws = accept(&backend, &tls).await;
        exchange(&mut ws, 3, "get_structure", json!({})).await;
        ws
    })
    .await
    .expect("usable successor within five seconds of partition");
    eprintln!(
        "partition to successful get_structure: {:?}",
        partition.elapsed()
    );

    // Reconnect the isolated replica and add a second contender. Kill the
    // communicating owner without running its shutdown path.
    std::fs::remove_file(b.join("api.sock")).unwrap();
    let _restored = task_api(&b, ports[0].port()).await;
    let _third = Process::spawn(&mut third, dir.path());
    wait_path(ports[4], "/standby", 200).await;
    wait_path(ports[5], "/standby", 200).await;
    exchange(&mut ws, 4, "get_structure", json!({})).await;
    let crash = tokio::time::Instant::now();
    bounded("usable successor within five seconds of SIGKILL", async {
        returned.child.kill().unwrap();
        returned.child.wait().unwrap();
        let mut successor = accept(&backend, &tls).await;
        exchange(&mut successor, 5, "get_structure", json!({})).await;
        ws = successor;
    })
    .await;
    eprintln!("SIGKILL to successful get_structure: {:?}", crash.elapsed());
    // Rebooted former owner: same device identity and local directories. Its
    // previous revision grants no priority over the surviving active generation.
    let _restarted = Process::spawn(&mut command, dir.path());
    wait_path(ports[3], "/standby", 200).await;
    wait_probe(ports[3], 503).await;
    assert!(
        timeout(Duration::from_secs(3), backend.accept())
            .await
            .is_err(),
        "a standby opened a second session after the former owner returned"
    );
    let structure = exchange(&mut ws, 6, "get_structure", json!({})).await;
    validate_structure(&structure).unwrap();
    wait_path(ports[3], "/standby", 200).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn native_demo_tls_events_reconnect_and_restart() {
    timeout(Duration::from_secs(40), async {
        let (directory, mut command, listener, tls) = fixture().await;
        command.env("DRIVER_DEVICE_LABEL", "Rust Test Device 2");
        let probe_socket = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let probe = probe_socket.local_addr().unwrap();
        command.args(["--control-port", &probe.port().to_string()]);
        drop(probe_socket);
        // A volume can survive an unclean shutdown. It cannot establish this process's session.
        let state = directory.path().join("state");
        std::fs::create_dir(&state).unwrap();
        std::fs::write(state.join("readiness"), "device=true\nvideoipath=true\n").unwrap();
        let mut first = Process::spawn(&mut command, directory.path());
        wait_probe(probe, 503).await;
        let mut backend = accept(&listener, &tls).await;
        wait_probe(probe, 200).await;
        let mut structure = exchange(&mut backend, 1, "get_structure", json!({})).await;
        assert_eq!(structure["label"], "Rust Test Device 2");
        validate_structure(&structure).unwrap();
        assert_eq!(structure["version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(structure["configuration_order"], "receivers_first");
        let read = json!({"location":null,"ids":["level","enabled","temperature","mode","signal_present"]});
        let initial = json!({"level":50,"enabled":true,"temperature":21.0,"mode":"standby","signal_present":true});
        assert_eq!(exchange(&mut backend, 2, "get_dynamic_values", read.clone()).await, initial);
        assert_eq!(exchange(&mut backend, 3, "alarms", json!({})).await, json!([]));

        assert_eq!(exchange(&mut backend, 4, "set_dynamic_values", json!({"location":null,"values":{
            "level":62,"enabled":"not-a-boolean","temperature":22.0,"mode":PAYLOAD
        }})).await, json!({"enabled":"Invalid value type","temperature":"Read-only parameter","mode":"Out of range"}));
        assert_eq!(bounded("one causal event", receive(&mut backend)).await, changed(json!({"level":62})));
        let mut updated = initial.clone();
        updated["level"] = json!(62);
        assert_eq!(exchange(&mut backend, 5, "get_dynamic_values", read.clone()).await, updated);

        // The fixed ten-second teaching clock is independent of backend writes.
        // Strict frame consumption also catches any delayed duplicate level event.
        let alarm = json!({"id":"Demo signal absent","location":null,
            "details":"Example alarm: timer-generated warning.","severity":"warning","service_affecting":false});
        timeout(Duration::from_secs(12), async {
            assert_eq!(receive(&mut backend).await, changed(json!({"signal_present":false})));
            assert_eq!(receive(&mut backend).await,
                json!({"message_id":null,"message_type":"async_alarm","data":alarm}));
        }).await.expect("teaching value and alarm events within twelve seconds");
        assert_eq!(exchange(&mut backend, 6, "alarms", json!({})).await, json!([alarm]));
        updated["signal_present"] = json!(false);
        assert_eq!(exchange(&mut backend, 7, "get_dynamic_values", read.clone()).await, updated);

        // Force loss of the backend transport while retaining the same OS process.
        drop(backend);
        wait_probe(probe, 503).await;
        let mut backend = accept(&listener, &tls).await;
        wait_probe(probe, 200).await;
        assert_eq!(exchange(&mut backend, 8, "get_structure", json!({})).await, structure);
        assert_eq!(exchange(&mut backend, 9, "get_dynamic_values", read.clone()).await, updated);
        assert_eq!(exchange(&mut backend, 10, "alarms", json!({})).await, json!([alarm]));
        first.terminate().await;
        assert!(TcpStream::connect(probe).await.is_err(), "probe still listening after shutdown");
        assert_eq!(std::fs::read_to_string(directory.path().join("state/readiness")).unwrap(),
            "device=false\nvideoipath=false\n");
        assert!(!directory.path().join("state/heartbeat").exists());
        drop(backend);

        // Remove the override: only the root label changes on the same node.
        command.env_remove("DRIVER_DEVICE_LABEL");
        structure["label"] = json!("External Driver API Example");
        let mut restarted = Process::spawn(&mut command, directory.path());
        let mut backend = accept(&listener, &tls).await;
        assert_eq!(exchange(&mut backend, 11, "get_structure", json!({})).await, structure);
        assert_eq!(exchange(&mut backend, 12, "get_dynamic_values", read).await, initial);
        assert_eq!(exchange(&mut backend, 13, "alarms", json!({})).await, json!([]));
        restarted.terminate().await;
    }).await.expect("native demo scenario must finish within forty seconds");
}
