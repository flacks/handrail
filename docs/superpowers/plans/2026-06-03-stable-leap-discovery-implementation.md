# Stable Leap Discovery Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make Handrail discover the Leap Motion V4L2 capture node from stable Linux metadata instead of relying on volatile `/dev/videoN` names.

**Architecture:** Keep Leap policy in config and hardware discovery in the Leap source module. `sources.leap.enabled` controls whether the daemon probes; `sources.leap.device_path` is only a manual override. Auto-discovery prefers `/dev/v4l/by-id` Leap capture symlinks, falls back to `/dev/video*` plus sysfs USB identity, and validates capture capability through the existing `v4l` crate.

**Tech Stack:** Rust 2024, `anyhow`, `serde`/TOML config, Linux sysfs, V4L2 through the existing `v4l` crate, Nix dev shell verification.

---

## File Structure

- Modify `src/config.rs`: change the Leap default `device_path` from `Some("/dev/video5")` to `None`, and update config tests so missing/null means auto-discovery.
- Modify `src/leap.rs`: add discovery helpers, pure selection logic for tests, sysfs identity reads, V4L capture-capability validation, and a public resolver used by the daemon.
- Modify `src/main.rs`: resolve the Leap path through `leap::resolve_device_path` instead of falling back to `/dev/video5`.
- Do not modify NixOS host config to pin a video node. `ruin` can later enable Leap with no `device_path` override once the new Handrail build is deployed.

## Task 1: Config Default Means Auto-Discovery

**Files:**

- Modify: `src/config.rs`

- [ ] **Step 1: Write the failing config default test**

Replace the current Leap default assertion in `config_defaults_enable_myo_and_disable_leap` with this exact assertion:

```rust
#[test]
fn config_defaults_enable_myo_and_disable_leap() {
    let cfg = Config::default();
    assert!(cfg.sources.myo.enabled);
    assert!(!cfg.sources.leap.enabled);
    assert_eq!(cfg.sources.leap.device_path, None);
}
```

- [ ] **Step 2: Run the targeted test and verify it fails**

Run: `rtk nix develop -c cargo test --lib config::tests::config_defaults_enable_myo_and_disable_leap`

Expected: FAIL because the current default is `Some("/dev/video5")`.

- [ ] **Step 3: Change the Leap device-path default**

In `src/config.rs`, change the Leap source default and helper to return no path:

```rust
impl Default for LeapSourceConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            device_path: defaults::leap_device_path(),
            width: defaults::leap_width(),
            height: defaults::leap_height(),
        }
    }
}
```

```rust
pub fn leap_device_path() -> Option<String> {
    None
}
```

The `Default` implementation shape stays the same; only `defaults::leap_device_path()` changes.

- [ ] **Step 4: Run the targeted test and verify it passes**

Run: `rtk nix develop -c cargo test --lib config::tests::config_defaults_enable_myo_and_disable_leap`

Expected: PASS.

- [ ] **Step 5: Checkpoint**

Do not commit unless explicitly asked. Record the changed file in `rtk git status --short`.

## Task 2: Pure Leap Candidate Selection

**Files:**

- Modify: `src/leap.rs`

- [ ] **Step 1: Write failing selection tests**

Add these test helpers and tests inside `src/leap.rs`'s existing `#[cfg(test)] mod tests`:

```rust
fn candidate(path: &str, source: DiscoverySource, vendor: &str, product: &str, has_capture: bool) -> DeviceCandidate {
    DeviceCandidate {
        path: PathBuf::from(path),
        source,
        vendor_id: Some(vendor.into()),
        product_id: Some(product.into()),
        has_capture,
    }
}

#[test]
fn select_device_uses_explicit_override_without_scanning() {
    let selected = select_device_path(
        Some("/tmp/manual-leap"),
        Vec::new(),
        Vec::new(),
    )
    .expect("override should select immediately");

    assert_eq!(selected, PathBuf::from("/tmp/manual-leap"));
}

#[test]
fn select_device_prefers_matching_by_id_capture_node() {
    let selected = select_device_path(
        None,
        vec![candidate(
            "/dev/v4l/by-id/usb-Leap_Motion_Leap_Motion_Controller-video-index0",
            DiscoverySource::ById,
            "f182",
            "0003",
            true,
        )],
        vec![candidate("/dev/video9", DiscoverySource::VideoNode, "f182", "0003", true)],
    )
    .expect("matching by-id node should be selected");

    assert_eq!(
        selected,
        PathBuf::from("/dev/v4l/by-id/usb-Leap_Motion_Leap_Motion_Controller-video-index0")
    );
}

#[test]
fn select_device_ignores_metadata_only_leap_node() {
    let selected = select_device_path(
        None,
        vec![candidate(
            "/dev/v4l/by-id/usb-Leap_Motion_Leap_Motion_Controller-video-index1",
            DiscoverySource::ById,
            "f182",
            "0003",
            false,
        )],
        vec![candidate("/dev/video5", DiscoverySource::VideoNode, "f182", "0003", true)],
    )
    .expect("capture-capable fallback should be selected");

    assert_eq!(selected, PathBuf::from("/dev/video5"));
}

#[test]
fn select_device_ignores_non_leap_capture_cameras() {
    let err = select_device_path(
        None,
        Vec::new(),
        vec![candidate("/dev/video0", DiscoverySource::VideoNode, "1234", "5678", true)],
    )
    .expect_err("non-Leap camera should not match");

    assert!(
        err.to_string().contains("no f182:0003 V4L capture device found"),
        "unexpected error: {err:#}"
    );
}
```

Also add this import in the test module:

```rust
use std::path::PathBuf;
```

- [ ] **Step 2: Run tests and verify they fail to compile**

Run: `rtk nix develop -c cargo test --lib leap::tests::select_device_uses_explicit_override_without_scanning`

Expected: FAIL because `DeviceCandidate`, `DiscoverySource`, and `select_device_path` do not exist.

- [ ] **Step 3: Add minimal pure selection implementation**

Add these definitions near the top of `src/leap.rs` after `LeapFrame`:

```rust
const LEAP_VENDOR_ID: &str = "f182";
const LEAP_PRODUCT_ID: &str = "0003";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiscoverySource {
    ById,
    VideoNode,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DeviceCandidate {
    path: PathBuf,
    source: DiscoverySource,
    vendor_id: Option<String>,
    product_id: Option<String>,
    has_capture: bool,
}

fn is_leap_capture(candidate: &DeviceCandidate) -> bool {
    candidate.vendor_id.as_deref() == Some(LEAP_VENDOR_ID)
        && candidate.product_id.as_deref() == Some(LEAP_PRODUCT_ID)
        && candidate.has_capture
}

fn select_device_path(
    override_path: Option<&str>,
    by_id_candidates: Vec<DeviceCandidate>,
    video_candidates: Vec<DeviceCandidate>,
) -> Result<PathBuf> {
    if let Some(path) = override_path {
        return Ok(PathBuf::from(path));
    }

    by_id_candidates
        .into_iter()
        .chain(video_candidates)
        .find(is_leap_capture)
        .map(|candidate| candidate.path)
        .ok_or_else(|| anyhow::anyhow!("Leap discovery failed: no f182:0003 V4L capture device found"))
}
```

Also add this import at the top of `src/leap.rs`:

```rust
use std::path::{Path, PathBuf};
```

- [ ] **Step 4: Run Leap unit tests and verify they pass**

Run: `rtk nix develop -c cargo test --lib leap::tests`

Expected: PASS for existing telemetry tests plus new selection tests.

- [ ] **Step 5: Checkpoint**

Do not commit unless explicitly asked. Record the changed file in `rtk git status --short`.

## Task 3: Real Linux Device Discovery

**Files:**

- Modify: `src/leap.rs`

- [ ] **Step 1: Add failing integration-shaped unit tests for candidate building**

Add tests that exercise candidate filtering without touching real `/dev`:

```rust
#[test]
fn by_id_name_must_identify_leap_capture_index() {
    assert!(looks_like_leap_by_id_capture(Path::new(
        "/dev/v4l/by-id/usb-Leap_Motion_Leap_Motion_Controller-video-index0"
    )));
    assert!(!looks_like_leap_by_id_capture(Path::new(
        "/dev/v4l/by-id/usb-Leap_Motion_Leap_Motion_Controller-video-index1"
    )));
    assert!(!looks_like_leap_by_id_capture(Path::new(
        "/dev/v4l/by-id/usb-8SSC21D67479V1SR42X0BE6_Integrated_Camera_0001-video-index0"
    )));
}

#[test]
fn video_node_name_requires_video_prefix_and_number() {
    assert_eq!(video_node_name(Path::new("/dev/video5")).as_deref(), Some("video5"));
    assert_eq!(video_node_name(Path::new("/dev/not-video")).as_deref(), None);
    assert_eq!(video_node_name(Path::new("/dev/video-metadata")).as_deref(), None);
}
```

- [ ] **Step 2: Run tests and verify they fail to compile**

Run: `rtk nix develop -c cargo test --lib leap::tests::by_id_name_must_identify_leap_capture_index leap::tests::video_node_name_requires_video_prefix_and_number`

Expected: FAIL because `looks_like_leap_by_id_capture` and `video_node_name` do not exist.

- [ ] **Step 3: Add real discovery helpers**

Add these imports at the top of `src/leap.rs`:

```rust
use std::fs;
```

Add these helpers below `select_device_path`:

```rust
fn looks_like_leap_by_id_capture(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(|name| name.contains("Leap_Motion_Controller") && name.ends_with("video-index0"))
        .unwrap_or(false)
}

fn video_node_name(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    let suffix = name.strip_prefix("video")?;
    if suffix.is_empty() || !suffix.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(name.to_string())
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|s| s.trim().to_ascii_lowercase())
}

fn sysfs_usb_id(video_name: &str, id_file: &str) -> Option<String> {
    let mut path = PathBuf::from("/sys/class/video4linux");
    path.push(video_name);
    path.push("device/../");
    path.push(id_file);
    read_trimmed(&path)
}

fn has_video_capture(path: &Path) -> bool {
    Device::with_path(path)
        .and_then(|dev| dev.query_caps())
        .map(|caps| caps.capabilities.contains(v4l::capability::Flags::VIDEO_CAPTURE))
        .unwrap_or(false)
}
```

- [ ] **Step 4: Build real candidate readers**

Add these functions below the helpers:

```rust
fn candidate_from_path(path: PathBuf, source: DiscoverySource) -> DeviceCandidate {
    let resolved = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
    let video_name = video_node_name(&resolved).or_else(|| video_node_name(&path));
    let vendor_id = video_name
        .as_deref()
        .and_then(|name| sysfs_usb_id(name, "idVendor"));
    let product_id = video_name
        .as_deref()
        .and_then(|name| sysfs_usb_id(name, "idProduct"));

    DeviceCandidate {
        path,
        source,
        vendor_id,
        product_id,
        has_capture: has_video_capture(&resolved),
    }
}

fn by_id_candidates() -> Vec<DeviceCandidate> {
    let dir = Path::new("/dev/v4l/by-id");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut candidates: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| looks_like_leap_by_id_capture(path))
        .map(|path| candidate_from_path(path, DiscoverySource::ById))
        .collect();
    candidates.sort_by(|a, b| a.path.cmp(&b.path));
    candidates
}

fn video_node_candidates() -> Vec<DeviceCandidate> {
    let dir = Path::new("/dev");
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };

    let mut candidates: Vec<_> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| video_node_name(path).is_some())
        .map(|path| candidate_from_path(path, DiscoverySource::VideoNode))
        .collect();
    candidates.sort_by(|a, b| a.path.cmp(&b.path));
    candidates
}

pub fn resolve_device_path(override_path: Option<&str>) -> Result<PathBuf> {
    select_device_path(override_path, by_id_candidates(), video_node_candidates())
}
```

- [ ] **Step 5: Run Leap unit tests and cargo check**

Run: `rtk nix develop -c cargo test --lib leap::tests`

Expected: PASS.

Run: `rtk nix develop -c cargo check --bin handrail`

Expected: PASS.

- [ ] **Step 6: Checkpoint**

Do not commit unless explicitly asked. Record the changed file in `rtk git status --short`.

## Task 4: Daemon Uses Discovery Result

**Files:**

- Modify: `src/main.rs`
- Modify: `src/leap.rs`

- [ ] **Step 1: Replace daemon fallback with resolver**

In `src/main.rs`, replace the current `LeapConfig` construction inside `if cfg.sources.leap.enabled` with:

```rust
let leap_cfg = match leap::resolve_device_path(cfg.sources.leap.device_path.as_deref()) {
    Ok(device_path) => leap::LeapConfig {
        device_path: device_path.to_string_lossy().into_owned(),
        width: cfg.sources.leap.width,
        height: cfg.sources.leap.height,
    },
    Err(e) => {
        let label = format!("{e:#}");
        let raw = RawTelemetry::Myo {
            label: label.clone(),
        };
        {
            let mut guard = state.blocking_lock();
            guard.leap_state = DeviceState::Error;
            guard.leap_message = label;
            guard.last_raw_telemetry = Some(raw.clone());
        }
        let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw));
        return;
    }
};
```

Keep the existing `spawn_blocking` capture branch. The resolver should run inside the blocking task so V4L probing does not block async startup.

- [ ] **Step 2: Adjust the blocking task boundary**

Move `resolve_device_path` into the closure so the `return` exits only the closure:

```rust
tokio::task::spawn_blocking(move || {
    let leap_cfg = match leap::resolve_device_path(leap_device_path.as_deref()) {
        Ok(device_path) => leap::LeapConfig {
            device_path: device_path.to_string_lossy().into_owned(),
            width: leap_width,
            height: leap_height,
        },
        Err(e) => {
            let label = format!("{e:#}");
            let raw = RawTelemetry::Myo {
                label: label.clone(),
            };
            {
                let mut guard = state.blocking_lock();
                guard.leap_state = DeviceState::Error;
                guard.leap_message = label;
                guard.last_raw_telemetry = Some(raw.clone());
            }
            let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw));
            return;
        }
    };

    match leap::capture_once(&leap_cfg) {
        Ok(frame) => {
            let t = leap::frame_telemetry(frame.frame, frame.width, frame.height, &frame.bytes);
            let raw = RawTelemetry::LeapFrame(t.clone());
            {
                let mut guard = state.blocking_lock();
                guard.leap_state = DeviceState::Streaming;
                guard.leap_message = format!("captured frame {} from {}", t.frame, leap_cfg.device_path);
                guard.last_raw_telemetry = Some(raw.clone());
            }
            let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw));
        }
        Err(e) => {
            let label = format!("leap capture failed: {e:#}");
            let raw = RawTelemetry::Myo {
                label: label.clone(),
            };
            {
                let mut guard = state.blocking_lock();
                guard.leap_state = DeviceState::Error;
                guard.leap_message = label;
                guard.last_raw_telemetry = Some(raw.clone());
            }
            let _ = telemetry_tx.send(Telemetry::RawTelemetry(raw));
        }
    }
});
```

Before the closure, clone scalar config into owned variables:

```rust
let leap_device_path = cfg.sources.leap.device_path.clone();
let leap_width = cfg.sources.leap.width;
let leap_height = cfg.sources.leap.height;
```

- [ ] **Step 3: Run daemon check**

Run: `rtk nix develop -c cargo check --bin handrail`

Expected: PASS.

- [ ] **Step 4: Run library tests**

Run: `rtk nix develop -c cargo test --lib`

Expected: PASS.

- [ ] **Step 5: Checkpoint**

Do not commit unless explicitly asked. Record changed files in `rtk git status --short`.

## Task 5: Enable Leap on Ruin Without a Dynamic Device Path

**Files:**

- Modify: `/home/jean/Sources/nixos/system/machine/ruin/default.nix`

- [ ] **Step 1: Add a generated Handrail config that enables Leap only**

Set `module.handrail.configFile` in the existing `handrail` block:

```nix
handrail = {
  configFile = pkgs.writeText "handrail-ruin.toml" ''
    [sources.leap]
    enabled = true
  '';
  enable = true;
  user = "jean";
  installGui = true;
};
```

Do not set `device_path`.

- [ ] **Step 2: Evaluate the generated service command**

Run: `rtk nix eval --raw .#nixosConfigurations.ruin.config.systemd.user.services.handrail.serviceConfig.ExecStart`

Expected: output includes `--config /nix/store/...-handrail-ruin.toml` and does not include `/dev/video`.

- [ ] **Step 3: Build the ruin system closure**

Run: `rtk nix build .#nixosConfigurations.ruin.config.system.build.toplevel`

Expected: PASS.

- [ ] **Step 4: Checkpoint**

Do not commit unless explicitly asked. Record changed files in both repos with `rtk git status --short`.

## Task 6: Hardware Verification on Ruin

**Files:**

- No code files. Runtime verification only.

- [ ] **Step 1: Verify stable Leap metadata still exists**

Run: `rtk ssh ruin "rtk ls -l /dev/v4l/by-id; rtk read /sys/class/video4linux/video5/device/../idVendor; rtk read /sys/class/video4linux/video5/device/../idProduct"`

Expected: by-id listing includes the Leap controller; vendor is `f182`; product is `0003`.

- [ ] **Step 2: Run a manual daemon smoke test with generated config**

From `/home/jean/Projects/handrail`, create no local config files. Run the built daemon through Nix shell using process substitution only if needed, or use the NixOS generated config after rebuild/test.

Preferred after deployment: `rtk ssh ruin "XDG_RUNTIME_DIR=/run/user/1000 systemctl --user restart handrail.service && XDG_RUNTIME_DIR=/run/user/1000 journalctl --user -u handrail.service -n 80 --no-pager"`

Expected: logs include Handrail startup and either captured Leap frame telemetry or a clear discovery/capture error. No log should mention falling back to `/dev/video5`.

- [ ] **Step 3: Verify GUI status**

With `handrail-gui` connected to `/run/user/1000/handrail.sock`, request or wait for a daemon snapshot.

Expected: Leap device state is `streaming` with a message like `captured frame ... from /dev/v4l/by-id/...video-index0`, or a clear discovery error if hardware is unplugged.

- [ ] **Step 4: Final verification commands**

Run from `/home/jean/Projects/handrail`:

```bash
rtk nix develop -c cargo test --lib
rtk nix develop -c cargo check --bin handrail
rtk nix develop -c cargo check --features gui --bin handrail-gui
rtk nix develop -c cargo check --features tui --bin handrail-tui
rtk git diff --check
```

Run from `/home/jean/Sources/nixos`:

```bash
rtk nix build .#nixosConfigurations.ruin.config.system.build.toplevel
rtk git diff --check
```

Expected: all commands pass.

## Self-Review

- Spec coverage: the plan implements optional override, auto-discovery, by-id preference, sysfs USB ID fallback, capture validation, no `/dev/videoN` pin in host config, and clear error reporting.
- Placeholder scan: no `TBD`, `TODO`, or unspecified test steps remain.
- Type consistency: plan consistently uses `resolve_device_path`, `select_device_path`, `DeviceCandidate`, and `DiscoverySource` in `src/leap.rs`.
- User constraint: commit steps are replaced with checkpoints because the active session says not to commit unless explicitly requested.
