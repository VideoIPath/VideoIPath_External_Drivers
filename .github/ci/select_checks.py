"""Select CI jobs from the complete PR or push diff, including both sides of moves."""

import json
import os
from pathlib import Path
import subprocess


EXAMPLE = "examples/rust_example/"
FRAME_DOCS = {EXAMPLE + name for name in ("README.md", "docs/REDUNDANT_SDP.md")}


def frame_blocks(document):
    # Match the two literal splits in tests/documented_frames.rs, including order.
    return [block.split(b"```", 1)[0] for block in document.split(b"```json\n")[1:]]


def unchanged_frame_docs(paths, base, head):
    unchanged = set()
    for path in FRAME_DOCS.intersection(paths):
        versions = [subprocess.run(["git", "show", f"{rev}:{path}"], capture_output=True)
                    for rev in (base, head)]
        # A missing document (including a delete/rename) must still exercise include_str!.
        before, after = versions
        if (before.returncode == after.returncode == 0
                and frame_blocks(before.stdout) == frame_blocks(after.stdout)):
            unchanged.add(path)
    return unchanged


def select(paths, *, full=False, unchanged_frames=()):
    full = full or any(p.startswith((".github/workflows/", ".github/ci/")) for p in paths)
    shared = full or any(p.startswith(("schemas/", "tools/")) and not p.endswith(".md") for p in paths)
    packaging = frames = bundle = runtime = False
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
            bundle = True
        if not path.startswith(EXAMPLE):
            continue
        name = path.removeprefix(EXAMPLE)
        if name.startswith("src/"):
            # The packaged Docker build consumes the entire src tree, including non-Rust files.
            rust = image = True
        elif path in FRAME_DOCS:
            frames |= path not in unchanged_frames
        elif name in {"deployment/DRIVERHUB.md", "CHANGELOG.md", "THIRD_PARTY.md"}:
            bundle = True
        elif name.endswith(".md"):
            continue
        elif name in {"compose.yaml", ".env.example", "driver-config.json"}:
            runtime = bundle = True
        elif name in {"compose.build.yaml", "scripts/check-compose.sh", "scripts/runtime-smoke.sh"}:
            runtime = True
        elif name.startswith(("tests/", "examples/", "tools/")) or name in {"scripts/soak.sh", "rust-toolchain.toml"}:
            rust = True
        elif name in {"scripts/package-driverhub.py", "scripts/distribution.py", "driver-release-metadata.json"}:
            packaging = image = True
        elif name.startswith("deployment/"):
            runtime = True
        else:
            # Includes new build inputs until we know a narrower set is sufficient.
            rust = image = True

    return dict(all_drivers=shared, drivers=sorted(drivers), contracts=shared,
                packaging=packaging and not shared, rust=rust, frames=frames and not rust,
                bundle=bundle and not image, runtime=runtime and not image, image=image)


def main():
    event = os.environ["GITHUB_EVENT_NAME"]
    payload = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text())
    paths = []
    unchanged = set()
    full = event == "workflow_dispatch"
    if not full:
        if event == "pull_request":
            pr = payload["pull_request"]
            head = pr["head"]["sha"]
            ancestor = subprocess.run(["git", "merge-base", pr["base"]["sha"], head], capture_output=True)
            base = ancestor.stdout.decode().strip()
            full = ancestor.returncode != 0
        else:
            base, head = payload["before"], payload["after"]
    if not full:
        # A new branch or rewritten history may have no available "before" commit.
        diff = subprocess.run(["git", "diff", "--name-only", "--no-renames", "-z", base, head, "--"],
                              stdout=subprocess.PIPE)
        full = diff.returncode != 0
        paths = [os.fsdecode(p) for p in diff.stdout.split(b"\0") if p]
        unchanged = unchanged_frame_docs(paths, base, head)
    plan = select(paths, full=full, unchanged_frames=unchanged)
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
                "frames": "Executable JSON fences changed or could not be compared.",
                "bundle": "Verify the offline deployment bundle without building the driver image.",
                "runtime": "Check runtime configuration and smoke-test a matching verified image.",
                "image": "Build, packaging or runtime inputs changed: verify the Rust example image.",
            }
            for key, reason in reasons.items():
                if plan[key]:
                    triggers = [p for p in paths if select([p], unchanged_frames=unchanged)[key]]
                    print(f"- {reason}", file=summary)
                    for path in triggers:
                        print(f"      {ascii(path)}", file=summary)


if __name__ == "__main__":
    main()
