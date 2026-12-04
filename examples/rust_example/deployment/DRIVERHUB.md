# Run the Rust example with DriverHub

`rust-example` teaches the external-driver API using an in-memory device. There is no physical-device address, device firmware, or vendor credential to configure. No VideoIPath release or physical device is claimed as commissioned. The supported package platform is Linux x86-64 (`linux/amd64`); use Docker Engine and Compose v2 with `--wait` and `--pull never`.

## Import and configure

1. Version 0.8.0 requires a Driver Hub build that understands the schema v3 standby protocol `nomad-cas-v2`. Transfer the release record, `driver-config.json`, the named `.oci.tar.gz` and `deployment.tar.gz`. DriverHub must verify their checksums, image digest and platform before installation. A local package is a customer build. Retain the verified files for recovery.
2. Import the verified OCI image into the local runtime. Without DriverHub, on a matching host with Skopeo, decompress the verified image archive to `image.tar` and run `skopeo copy oci-archive:image.tar docker-daemon:local/rust-example:<unique-tag>` using a unique local tag for this digest. Extract the verified deployment bundle into a new directory and run the remaining commands there.
3. Set `DRIVER_IMAGE` to the verified local image reference and `COMPOSE_PROJECT_NAME` to the persistent name for this instance. DriverHub's site configuration or a manually prepared `.env` supplies these deployment settings. The bundled `.env.example` documents defaults and host controls.
4. Supply the full `wss://<host>/x-driver/v1` endpoint, a stable non-placeholder node UUID, and a local credential reference for `videoipathToken`. The process reads the resolved secret in `VIDEOIPATH_TOKEN`; it does not read a token file. Keep actual values out of release files and logs. For manual Compose, copy `.env.example` to `.env` with mode `0600`; edit privately and single-quote literal values containing `$` or `#`. Exported environment variables take precedence over `.env`.
5. Prepare the shared host lock directory (default `/var/lock/videoipath-drivers`, UID:GID `10001:10001`, mode `0700`). Every instance on that host must bind the same underlying lock directory. Create `deployment/certificates/` even when using system trust. For a private CA, place only the public certificate there and set `VIDEOIPATH_CA_BUNDLE` to its readable container path under `/etc/rust-example/certificates/`. The process needs outbound access to the configured VideoIPath endpoint. Driver Hub maps a port for the control check; manual Compose publishes no host port.

## Set the label advertised to VideoIPath

With the 0.6.0 image and its matching declaration, open the instance in Driver Hub → **Configuration → Edit**, enter `Rust Test Device 2` for `deviceLabel`, and apply the configuration to restart the driver. Keep the existing node ID. For manual Compose, set `DRIVER_DEVICE_LABEL='Rust Test Device 2'` in `.env` and recreate the driver container.

After reconnect, the driver returns the new root label in `get_structure`. Find the existing node ID in VideoIPath Inventory to verify the result. Omitting the input keeps `External Driver API Example`; an explicitly empty string is invalid. The pencil that edits the Hub display name changes only what Driver Hub shows.

## Validate before stopping an existing instance

Validate the intended settings against this version's `driver-config.json`. Then run the candidate image's own parser using the **target** Compose settings. This also checks UUID/URL rules, readable CA path, and related timeouts; it does not acquire the node lock, open a connection or print setting values:

```sh
docker compose -f compose.yaml config --quiet
docker compose -f compose.yaml run --rm --no-deps --pull never driver check-config
```

For standalone Compose, stop the previous owner before starting the replacement, including when moving between hosts. Never run two standalone instances using the same node UUID. Retain the same project name, UUID, credential reference and trust configuration.

```sh
docker compose -f compose.yaml up -d --wait --no-build --pull never
docker compose -f compose.yaml exec -T driver rust-example health
docker compose -f compose.yaml exec -T driver rust-example status
```

`health` checks the local heartbeat. `videoipath=true` in `status` indicates a backend connection; `device=true` refers to the in-memory model.

### Instance status in Driver Hub

- **Connected:** The image starts `driver --control-port 8080`. Nomad maps a host port to container port `8080` and sends `GET /control` every 10 seconds. The empty response is `200` only while the authenticated WebSocket is open and the demo device is available; otherwise it is `503`. The probe reads process memory, so an old readiness file cannot make a new instance appear connected. A silent connection loss may take up to the session's 60-second idle timeout to detect. Hub shows a result aged 30 seconds or more as unknown.
- **Approved in VideoIPath:** Look up the instance's stable node ID in VideoIPath Inventory. The WebSocket handshake and structure discovery do not establish approval. For a functional check after adding the device, read `audio_gain`.

The supplied Compose file and native `driver` command do not enable the listener. For a manual probe, start `rust-example driver --control-port <port>`; it serves unauthenticated plain HTTP on all IPv4 interfaces. Driver Hub always uses the port declared in `driver-config.json`.

## Recovery and rollback

Back up the protected site settings, UUID, CA references and the previous four package files before upgrading. The named volume holds diagnostics; it does not persist the demo's controls or alarms. Record desired demo values and reapply after restart. To roll back a standalone deployment, stop the current instance, restore the previous deployment files and image, validate the previous configuration, and start it as the sole owner. For a standalone host move, fence the old instance first; Compose has no cross-host lock. See `RELEASE-NOTES.md` for version-specific migration limits.

### Active/passive standby (schema v3)

Set `replicas` to 2 or 3 to run one active driver and up to two standbys on distinct eligible Nomad clients. Each replica uses the Nomad Task API and its workload identity to conditionally update `driver-standby/<node UUID>` in the job's namespace. Only the confirmed owner connects to VideoIPath. The demo's in-memory settings are local to each replica.

For upgrade or rollback between `nomad-lock-v1` (0.7.0) and `nomad-cas-v2` (0.8.0), stop the deployment and confirm **all** previous driver processes have exited before changing versions. Do not edit or delete the coordination variable while any replica can still run. The namespace, device UUID and ACL path stay the same.

There is no preferred node or automatic failback. If a standby takes over and the former owner restarts, the returning process starts passive and does not connect to VideoIPath while the new owner keeps renewing. It can take over again only by winning a new election.

#### Configure Nomad lock access

On an **ACL-enabled** cluster, a Nomad administrator must grant the driver's workload identity `write` on the lock path before starting multiple replicas. Driver Hub exposes the workload identity when it creates the job, but the token configured in Driver Hub for managing jobs does not grant permissions to the workload. On an ACL-disabled cluster, no ACL policy is needed; the job still uses its workload identity to authenticate to the Task API. A single replica (`replicas: 1`, the default) does not use a Nomad lock.

**One-time setup for a dedicated Driver Hub namespace.** Use this option when all workloads in the namespace can be trusted with all driver lock paths in that namespace. Run the following with a Nomad management token. Skip the namespace creation command if it already exists:

```sh
nomad namespace apply -description="Driver Hub deployments" driverhub
nomad acl policy apply -namespace=driverhub driverhub-standby - <<'HCL'
namespace "driverhub" {
  variables {
    path "driver-standby/*" {
      capabilities = ["write"]
    }
  }
}
HCL
```

In **Driver Hub → Environment → Nomad → Configuration**, set the namespace to `driverhub` and supply a Nomad token authorized to manage jobs there. Once saved, this is the target for new deployments. Driver Hub clears the site's VideoIPath defaults when the namespace changes; reconfigure them if your deployments use those defaults. Existing jobs keep their original namespace. To move a deployment while keeping its node UUID, stop the old deployment and verify that all its replicas have exited before starting it in the new namespace. Locks in different namespaces do not coordinate with each other.

**Per-deployment setup for a shared namespace or driver isolation.** Stage the deployment to get its node UUID. Replace `UUID` with that lowercase UUID and `default` with the job's actual namespace in the command and policy. This grants access only to the `driver` task of that deployment:

```sh
nomad acl policy apply -namespace=default -job=driverhub-UUID -group=device -task=driver standby-UUID - <<'HCL'
namespace "default" {
  variables {
    path "driver-standby/UUID" {
      capabilities = ["write"]
    }
  }
}
HCL
```

#### Verify the deployment

Use `nomad job status -namespace='*'` to confirm that the job is in the namespace covered by the policy. Once the replicas settle, expect one active replica with `active: Nomad lease acquired` in its log and a successful `GET /control` once connected. The other replicas should return `200` from `GET /standby` on the control port. A conflicting heartbeat revision is normal. Repeated `passive: cannot establish ownership` warnings indicate that coordination failed; check the job namespace, policy attachment, variable path and Nomad latency. A five-second handoff target assumes a ready standby, responsive Nomad quorum and a reachable backend. Measure the first successful device operation after the fault independently of Hub's health-check sampling.
