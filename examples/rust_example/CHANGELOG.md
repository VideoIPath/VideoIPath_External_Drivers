# Changelog

## [0.8.1] — 2026-12-04

- Keep the current standby owner through short Nomad transport interruptions when a conditional renewal can still be confirmed within its existing permit. A conflicting revision or expired deadline still ends the session.
- The crash-recovery test restarts the former owner and checks that the successor's original session still answers. Version 0.8.1 uses the same `nomad-cas-v2` protocol, device UUID and Nomad ACL as 0.8.0; no configuration migration is needed to upgrade or roll back between them.

## [0.8.0] — 2026-12-04

- Uses `nomad-cas-v2` for fast cooperative crash and partition handoff with two or three replicas, reusing the device's existing Nomad variable write grant. Single-replica deployments still run without election.
- Requires Driver Hub support for `nomad-cas-v2`. Stop and verify exit of all replicas before migrating from, or rolling back to, 0.7.0. Never mix the two election protocols.

## [0.7.0] — 2026-12-04

- Adds optional Nomad active/passive standby (two or three replicas). One replica remains the default. Driver Hub v0.2.3 or later is required for the v3 declaration. The `VERSION` file identifies the software version separately from Hub's unique local build ID.
- To roll back to 0.6.2, stop all replicas and confirm exit, restore the previous image and settings without the `replicas` input, and use the same device UUID. Demo state is not replicated.

## [0.6.2] — 2026-11-30

- The release manifest declares `rust` as the driver's implementation language. No settings migration is needed.
- To upgrade or roll back, keep the previous package and site settings. Stop the current instance and start the target version with the same node UUID and credential references. Reapply any desired in-memory demo state after restart.

## [0.6.1] — 2026-11-30

- The `Demo signal absent` warning now says “Example alarm: timer-generated warning.” Its ID, severity and timer behavior are unchanged.
- To upgrade from 0.6.0, retain the previous package and site settings, then replace the image and deployment files using the same node UUID. No input migration is needed. To roll back, stop 0.6.1 and start 0.6.0 with the saved settings. Reapply any desired in-memory demo state after restart.

## [0.6.0] — 2026-11-29

- Set the optional `deviceLabel` input (`DRIVER_DEVICE_LABEL`) to change the root label advertised to VideoIPath after restart. Omitting it keeps `External Driver API Example`. The node UUID and module and port IDs are unchanged.

## [0.5.0] — 2026-11-28

- Declare the Driver Hub `GET /control` check on container port 8080. **Connected** reflects the current authenticated session and demo-device availability. Inventory approval still requires checking the node ID in VideoIPath. Existing instances need the new image and matching declaration to gain the check; no input migration is required.
- Native `driver` and the supplied Compose deployment keep their existing local heartbeat and readiness commands. The image's default command additionally enables the HTTP listener for Driver Hub.

## [0.4.0] — 2026-11-28

- `driver-config.json` uses schemaVersion 2 to declare what the configuration parser already enforces. `videoipathUrl` accepts only `wss://<host>/x-driver/v1` without credentials, query or fragment; `logLevel` and `configurationOrder` accept only their listed words. Runtime behavior is unchanged. `tests/declared-values.json` checks the declaration against the parser and lists the rules the declaration cannot express.
- The image is built from the same Dockerfile, sources and locked dependencies as 0.3.0; only the reported version differs.

### Migrating from 0.3 to 0.4

Nothing changes for manual Compose installations. A Driver Hub release that does not read schemaVersion 2 refuses the 0.4 package and source builds of this directory; keep using 0.3.0 with it. Input names, bindings and defaults are unchanged, so values saved for 0.3.0 carry over, but a value 0.3.0 accepted at deployment and then refused at start-up (such as a `ws://` URL) is now refused before deployment.

## [0.3.0] — 2026-11-26

- Add DriverHub v1 packaging and offline configuration preflight for the Rust teaching example. The stable ID is `rust-example`; packaging does not change the node UUID, demo state, or commissioning status.
- Make 0.3.0 a single-process API example with DemoDevice, one-service Compose, and an opt-in device lab instead of an embedded simulator platform.
- Add a credential-free API walkthrough and deterministic in-memory demo tests for values, alarms, SDP, and configuration drift.
- Lead with API lessons and a tested gain-control walkthrough; explain how to replace simulated behavior with your device's capabilities rather than copy the sample architecture.
- Extend the 0.2.0 example with redundant SDP, selectable receiver resource partners, boundary tests, and opt-in local soak validation.

### Migrating from 0.2 to 0.3

Stop the entire 0.2 Compose project (both services) before starting the 0.3 driver.
Keep the 0.2 image and its matching Compose and configuration files for rollback,
preserve the node UUID, and reapply demo state after restart. See
[stop, upgrade and roll back](OPERATIONS.md#4-stop-upgrade-and-roll-back).

## [0.1.0] — 2026-09-30

- Add the Rust 0.1.0 reference driver, independent simulator, documented protocol scenarios, secure Compose delivery, and local test suite; live VideoIPath commissioning remains separate.
