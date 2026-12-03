"""Select CI jobs from the complete PR or push diff, including both sides of moves."""

import json
import os
from pathlib import Path
import subprocess


def select(paths, *, full=False):
    full = full or any(p.startswith((".github/workflows/", ".github/ci/")) for p in paths)
    shared = full or any(p.startswith(("schemas/", "tools/")) and not p.endswith(".md") for p in paths)
    packaging = frames = False
    rust = image = full
    drivers = set()
    for path in paths:
        parts = path.split("/")
        if path.startswith("Drivers/") and len(parts) >= 4 and not path.endswith((".md", "/.keep")):
            drivers.add("/".join(parts[:3]))
        if path.startswith("examples/") and "/".join(parts[2:]) in {
            "Dockerfile", "driver-config.json", "tests/declared-values.json"
        }:
            drivers.add("/".join(parts[:2]))

        if path == "LICENSE":
            image = True
        if not path.startswith("examples/rust_example/"):
            continue
        name = path.removeprefix("examples/rust_example/")
        if name in {"README.md", "docs/REDUNDANT_SDP.md"}:
            frames = True  # documented_frames.rs compiles these documents into tests.
        elif name in {"deployment/DRIVERHUB.md", "CHANGELOG.md", "THIRD_PARTY.md"}:
            image = True  # Shipped in the offline release bundle.
        elif name.endswith(".md"):
            continue
        elif name.startswith(("tests/", "examples/", "tools/")) or name in {
            "scripts/check-compose.sh", "scripts/soak.sh", "rust-toolchain.toml"
        }:
            rust = True
        elif name in {"scripts/package-driverhub.py", "scripts/distribution.py", "driver-release-metadata.json"}:
            packaging = image = True
        elif name.startswith("deployment/") or name == "scripts/runtime-smoke.sh":
            image = True
        else:
            # Includes new build inputs until we know a narrower set is sufficient.
            rust = image = True

    return dict(all_drivers=shared, drivers=sorted(drivers), contracts=shared,
                packaging=packaging and not shared, rust=rust, frames=frames and not rust, image=image)


def main():
    event = os.environ["GITHUB_EVENT_NAME"]
    payload = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    paths = []
    full = event == "workflow_dispatch"
    if not full:
        if event == "pull_request":
            pr = payload["pull_request"]
            revisions = [pr["base"]["sha"] + "..." + pr["head"]["sha"]]
        else:
            revisions = [payload["before"], payload["after"]]
        # A new branch or rewritten history may have no available "before" commit.
        diff = subprocess.run(["git", "diff", "--name-only", "--no-renames", "-z", *revisions, "--"],
                              stdout=subprocess.PIPE)
        full = diff.returncode != 0
        paths = [os.fsdecode(p) for p in diff.stdout.split(b"\0") if p]
    plan = select(paths, full=full)
    plan["drivers"] = [d for d in plan["drivers"] if Path(d).is_dir()]
    with open(os.environ["GITHUB_OUTPUT"], "a") as output:
        for key, value in plan.items():
            print(f"{key}={json.dumps(value)}", file=output)
    print(json.dumps(plan, indent=2))
    with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
        print("### Check selection", file=summary)
        if full:
            print("Full suite: manual run or unavailable diff.", file=summary)
        elif any(p.startswith((".github/workflows/", ".github/ci/")) for p in paths):
            print("Full suite: CI configuration changed.", file=summary)
        elif not any(plan.values()):
            print("No tested inputs changed.", file=summary)
        else:
            reasons = {
                "all_drivers": "Shared schemas or tooling changed: check every driver.",
                "drivers": "Driver inputs changed: check the affected directories.",
                "contracts": "Shared schemas or tooling changed: run the contract suite.",
                "packaging": "Packager inputs changed: run the package contract tests.",
                "rust": "Rust source, tests or deployment inputs changed: run Rust checks.",
                "frames": "Tested documentation changed: verify the documented protocol frames.",
                "image": "Build, packaging or runtime inputs changed: verify the Rust example image.",
            }
            for key, reason in reasons.items():
                if plan[key]:
                    print(f"- {reason}", file=summary)


if __name__ == "__main__":
    main()
