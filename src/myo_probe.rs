//! Bounded, one-shot Myo GATT diagnostic. No raw samples are retained or printed.

mod activity;

use activity::{Activity, Change};
use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, ensure};
use bluer::{Address, Device, Session, gatt::remote::Characteristic};
use futures::{
    StreamExt,
    stream::{BoxStream, SelectAll},
};
use tokio::signal::unix::{SignalKind, signal};
use tokio::time::timeout;

use crate::protocol::{self, ClassifierEvent, ClassifierMode, EmgMode, ImuMode, Pose};

const PROBE: Duration = Duration::from_secs(5);
const COMPARE: Duration = Duration::from_secs(30);
const CLEANUP_TIMEOUT: Duration = Duration::from_secs(3);

pub async fn run(address: &str) -> Result<()> {
    probe(address, false).await
}

pub async fn compare(address: &str) -> Result<()> {
    probe(address, true).await
}

async fn probe(address: &str, comparing: bool) -> Result<()> {
    let window = if comparing { COMPARE } else { PROBE };
    let address: Address = address.parse().context("Invalid Bluetooth address")?;
    let device = timeout(Duration::from_secs(5), async {
        let session = Session::new().await?;
        let adapter = session.default_adapter().await?;
        ensure!(
            adapter.is_powered().await?,
            "Bluetooth adapter is powered off"
        );
        let device = adapter.device(address)?;
        ensure!(
            !device
                .is_connected()
                .await
                .context("Cannot check Myo connection. Is this address known to BlueZ?")?,
            "Myo already connected. Stop the other client before probing"
        );
        Ok::<_, anyhow::Error>(device)
    })
    .await
    .context("BlueZ lookup timed out")??;

    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let mut active = None;
    let mut hangup = signal(SignalKind::hangup())?;
    let measure = async {
        let probe = active.insert(Probe::subscribe(&device).await?);
        probe.capture(window, comparing).await
    };
    let result = tokio::select! {
        _ = interrupt.recv() => Err(anyhow!("Myo probe interrupted")),
        _ = terminate.recv() => Err(anyhow!("Myo probe terminated")),
        _ = hangup.recv() => Err(anyhow!("Myo probe window closed")),
        result = async {
            // A second Err is the adapter's rejection. Another client may have
            // won a race to connect, so don't issue Disconnect in that case.
            match timeout(Duration::from_secs(10), device.connect()).await {
                Err(_) => Ok(Err(anyhow!("Myo connection timed out. Check that the band is awake and unplugged"))),
                Ok(Err(e)) => Err(anyhow!(e).context("Cannot connect to Myo")),
                Ok(Ok(())) => Ok(timeout(Duration::from_secs(12) + window, measure)
                    .await.context("Myo probe timed out").and_then(|r| r)),
            }
        } => result?,
    };

    // Keep subscriptions alive until the disable command finishes. Dropping
    // them earlier could race BlueZ's StopNotify calls against the write.
    finish(
        result,
        async {
            if let Some(probe) = active {
                let stop =
                    protocol::cmd_set_mode(EmgMode::None, ImuMode::None, ClassifierMode::Disabled);
                probe
                    .command
                    .write(&stop)
                    .await
                    .context("Cannot disable Myo streams")?;
            }
            Ok(())
        },
        async { device.disconnect().await.context("Cannot disconnect Myo") },
    )
    .await
}

async fn finish(
    result: Result<()>,
    disable: impl Future<Output = Result<()>>,
    disconnect: impl Future<Output = Result<()>>,
) -> Result<()> {
    let stop = timeout(CLEANUP_TIMEOUT, disable)
        .await
        .context("Disabling Myo streams timed out")
        .and_then(|r| r);
    let close = timeout(CLEANUP_TIMEOUT, disconnect)
        .await
        .context("Myo disconnect timed out")
        .and_then(|r| r);
    let errors: Vec<_> = [result, stop, close]
        .into_iter()
        .filter_map(Result::err)
        .map(|error| format!("{error:#}"))
        .collect();
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}

struct Probe {
    command: Characteristic,
    streams: SelectAll<BoxStream<'static, (Feed, Vec<u8>)>>,
}

impl Probe {
    async fn subscribe(device: &Device) -> Result<Self> {
        let mut chars = HashMap::new();
        let services = [
            protocol::svc_control(),
            protocol::svc_imu(),
            protocol::svc_classifier(),
            protocol::svc_emg(),
        ];
        for service in device.services().await? {
            if services.contains(&service.uuid().await?) {
                for ch in service.characteristics().await? {
                    chars.insert(ch.uuid().await?, ch);
                }
            }
        }
        let get = |id| {
            chars
                .get(&id)
                .with_context(|| format!("Missing Myo characteristic {id}"))
        };
        let info = get(protocol::char_myo_info())?
            .read()
            .await
            .context("Cannot read Myo info")?;
        let version = get(protocol::char_firmware_version())?
            .read()
            .await
            .context("Cannot read Myo firmware")?;
        writeln!(std::io::stdout(), "{}", describe(&info, &version)?)?;

        let command = get(protocol::char_command())?.clone();
        let mut streams = SelectAll::new();
        for (feed, id) in [
            (Feed::Imu, protocol::char_imu_data()),
            (Feed::Classifier, protocol::char_classifier_event()),
            (Feed::Emg(0), protocol::char_emg_data_0()),
            (Feed::Emg(1), protocol::char_emg_data_1()),
            (Feed::Emg(2), protocol::char_emg_data_2()),
            (Feed::Emg(3), protocol::char_emg_data_3()),
        ] {
            let notifications = get(id)?
                .notify()
                .await
                .with_context(|| format!("Cannot subscribe to {feed:?}"))?;
            streams.push(notifications.map(move |data| (feed, data)).boxed());
        }
        Ok(Self { command, streams })
    }

    async fn capture(&mut self, window: Duration, comparing: bool) -> Result<()> {
        if comparing {
            writeln!(
                std::io::stdout(),
                "30 s comparison. Relax your hand and forearm for 2 s until READY.\n\
                 Activity measures muscle effort only. No desktop input is sent.\n\
                 Elapsed times use host receipt, including Bluetooth delay."
            )?;
        }
        let mode = protocol::cmd_set_mode(
            EmgMode::SendEmgRaw,
            ImuMode::SendData,
            ClassifierMode::Enabled,
        );
        self.command
            .write(&mode)
            .await
            .context("Cannot request raw EMG, IMU and classifier")?;
        let mut stats = Stats::default();
        let mut activity = Activity::default();
        let (mut onsets, mut releases, mut resets) = (0, 0, 0);
        let mut calibrated = false;
        let start = Instant::now();
        let mut watchdog = tokio::time::interval(Duration::from_millis(40));
        let deadline = tokio::time::sleep(window);
        tokio::pin!(deadline);
        loop {
            let packet = tokio::select! {
                biased;
                _ = &mut deadline => break,
                _ = watchdog.tick(), if comparing => None,
                packet = self.streams.next() => match packet {
                    Some(packet) => Some(packet),
                    None => break,
                }
            };
            let now = start.elapsed();
            let mut emg = None;
            if let Some((feed, data)) = &packet {
                if let Some(name) = stats.observe(*feed, data)
                    && comparing
                {
                    writeln!(
                        std::io::stdout(),
                        "{:>6} ms  classifier {name}",
                        now.as_millis()
                    )?;
                }
                if let Feed::Emg(index) = feed {
                    emg = Some((*index, data.as_slice()));
                }
            }
            if comparing && let Some(change) = activity.step(now, emg) {
                let event = match change {
                    Change::Ready => {
                        calibrated = true;
                        "READY. Slowly spread fingers, relax, make a fist, relax. Repeat."
                    }
                    Change::Onset => {
                        onsets += 1;
                        "activity onset"
                    }
                    Change::Release => {
                        releases += 1;
                        "activity release"
                    }
                    Change::Reset => {
                        resets += 1;
                        "activity reset after missing or invalid EMG. Relax until READY."
                    }
                };
                writeln!(std::io::stdout(), "{:>6} ms  {event}", now.as_millis())?;
            }
        }
        writeln!(std::io::stdout(), "{}", stats.report(start.elapsed()))?;
        if comparing {
            writeln!(
                std::io::stdout(),
                "Activity onsets={onsets} releases={releases} resets={resets}"
            )?;
            ensure!(calibrated, "Too little continuous EMG for a baseline");
        }
        ensure!(self.streams.len() == 6, "Myo stream closed during capture");
        stats.validate()
    }
}

// myohw_fw_info_t and myohw_fw_version_t. Never include serial_number in output.
fn describe(info: &[u8], version: &[u8]) -> Result<String> {
    ensure!(
        info.len() == 20,
        "Unexpected Myo info length {}",
        info.len()
    );
    ensure!(
        version.len() == 8,
        "Unexpected Myo version length {}",
        version.len()
    );
    let field = |i: usize| u16::from_le_bytes([version[i], version[i + 1]]);
    let (major, minor, patch, revision) = (field(0), field(2), field(4), field(6));
    let model = match revision {
        1 => "Myo Alpha REV-C",
        2 => "Myo REV-D",
        _ => "unknown",
    };
    let classifier = match info[8] {
        0 => "built-in",
        1 => "custom",
        _ => "unknown",
    };
    let sku = match info[12] {
        1 => "black",
        2 => "white",
        _ => "unknown",
    };
    Ok(format!(
        "{model} hardware={revision} sku={sku}({}) firmware={major}.{minor}.{patch}\n\
         classifier={classifier}({}) index={} has_custom={} stream_indicating={}",
        info[12], info[8], info[9], info[10], info[11]
    ))
}

#[derive(Debug, Clone, Copy)]
enum Feed {
    Imu,
    Classifier,
    Emg(usize),
}

#[derive(Default)]
struct Stats {
    emg: [usize; 4],
    imu: usize,
    classifier: usize,
    classifier_bytes: usize,
    events: BTreeMap<String, usize>,
    malformed: usize,
}

impl Stats {
    fn observe(&mut self, feed: Feed, data: &[u8]) -> Option<String> {
        match feed {
            Feed::Emg(i) if data.len() == 16 => self.emg[i] += 1,
            Feed::Imu if data.len() == 20 => self.imu += 1,
            // Some firmware sends extra fields after the three-byte header.
            Feed::Classifier if data.len() >= 3 => {
                self.classifier += 1;
                self.classifier_bytes += data.len();
                // The general parser logs unrecognized payloads at debug level.
                let name = if matches!(data[0], 1..=7) {
                    match protocol::parse_classifier_event(data) {
                        Ok(ClassifierEvent::Pose(Pose::Custom(_))) => "pose custom".into(),
                        Ok(ClassifierEvent::Pose(pose)) => format!("pose {}", pose.default_name()),
                        Ok(event) => format!("{event:?}"),
                        Err(_) => "unknown".into(),
                    }
                } else {
                    "unknown".into()
                };
                *self.events.entry(name.clone()).or_default() += 1;
                return Some(name);
            }
            _ => self.malformed += 1,
        }
        None
    }

    fn report(&self, elapsed: Duration) -> String {
        let seconds = elapsed.as_secs_f64();
        let emg: usize = self.emg.iter().sum();
        let events = if self.events.is_empty() {
            "no events, classifier support inconclusive".to_owned()
        } else {
            self.events
                .iter()
                .map(|(name, count)| format!("{name}={count}"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        format!(
            "Capture {seconds:.3} s, malformed={}\n\
             Raw EMG {emg} notifications, {} bytes, EMG0..3={:?}, {:.1} Hz per channel\n\
             IMU {} notifications, {} bytes, {:.1} Hz\n\
             Classifier {} events, {} bytes, {events}",
            self.malformed,
            emg * 16,
            self.emg,
            (emg * 2) as f64 / seconds,
            self.imu,
            self.imu * 20,
            self.imu as f64 / seconds,
            self.classifier,
            self.classifier_bytes
        )
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            !self.emg.contains(&0) && self.imu > 0,
            "Missing IMU or raw EMG stream"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn firmware_fields_use_little_endian_and_skip_serial() {
        let mut info = [0; 20];
        info[..13].copy_from_slice(&[99, 98, 97, 96, 95, 94, 5, 0, 1, 3, 1, 0, 2]);
        let version = [1, 0, 5, 0, 0xb2, 7, 2, 0];
        let description = describe(&info, &version).unwrap();
        assert!(description.contains("1.5.1970"));
        assert!(description.contains("REV-D"));
        assert!(description.contains("white"));
        assert!(description.contains("classifier=custom(1) index=3 has_custom=1"));
        info[..6].fill(0);
        assert_eq!(description, describe(&info, &version).unwrap());
        info[8] = 0;
        assert!(describe(&info, &version).unwrap().contains("built-in(0)"));
        assert!(describe(&info[..19], &version).is_err());
        assert!(describe(&info, &version[..7]).is_err());
    }

    #[test]
    fn counts_two_emg_samples_per_packet_and_all_four_streams() {
        let mut stats = Stats::default();
        for _ in 0..125 {
            for channel in 0..4 {
                stats.observe(Feed::Emg(channel), &[120; 16]);
            }
            stats.observe(Feed::Imu, &[90; 20]);
            stats.observe(Feed::Imu, &[90; 20]);
        }
        let report = stats.report(Duration::from_secs(5));
        assert!(report.contains("500 notifications"));
        assert!(report.contains("8000 bytes"));
        assert!(report.contains("200.0 Hz"));
        assert!(report.contains("50.0 Hz"));
        assert!(report.contains("inconclusive"));
        assert!(stats.validate().is_ok());
    }

    #[test]
    fn malformed_packets_do_not_count_as_live_streams() {
        let mut stats = Stats::default();
        stats.observe(Feed::Imu, &[0; 20]);
        for channel in 0..3 {
            stats.observe(Feed::Emg(channel), &[0; 16]);
        }
        stats.observe(Feed::Emg(3), &[0; 15]);
        stats.observe(Feed::Classifier, &[3, 4]);
        assert!(stats.validate().is_err());
        let report = stats.report(Duration::from_secs(1));
        assert!(report.contains("6.0 Hz"));
        assert!(report.contains("inconclusive"));
        assert!(report.contains("malformed=2"));
    }

    #[test]
    fn classifier_summary_only_includes_decoded_events() {
        let mut stats = Stats::default();
        stats.observe(Feed::Classifier, &[0x07, 1, 1, 0, 0, 0]);
        stats.observe(Feed::Classifier, &[0x03, 4, 0]);
        stats.observe(Feed::Classifier, &[0x03, 4, 0]);
        stats.observe(Feed::Classifier, &[0x03, 0xab, 0x7c]);
        stats.observe(Feed::Classifier, &[0xfa, 0xab, 0x7c]);
        let report = stats.report(Duration::from_secs(5));
        assert!(report.contains("ArmSynced"));
        assert!(report.contains("fingers_spread=2"));
        assert!(report.contains("custom=1"));
        assert!(report.contains("unknown=1"));
        assert!(!report.contains("7cab"));
        assert!(!report.contains("inconclusive"));
    }

    #[tokio::test]
    async fn setup_failure_and_stop_error_still_attempt_disconnect() {
        let disconnected = std::cell::Cell::new(false);
        let result = finish(
            Err(anyhow!("setup failed")),
            async { Err(anyhow!("stop failed")) },
            async {
                disconnected.set(true);
                Ok(())
            },
        )
        .await;
        assert!(disconnected.get());
        let message = format!("{:#}", result.unwrap_err());
        assert!(message.contains("setup failed"));
        assert!(message.contains("stop failed"));
    }
}
