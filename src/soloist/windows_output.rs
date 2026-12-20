//! Output selection for Windows Soloist builds that accept a WASAPI endpoint ID.
use super::OutputSelection;
use fastframe_audio::{DeviceInfo, OpenError};

const FLAG: &str = "--audio-device";

fn advertises_endpoint(help: &[u8]) -> bool {
    String::from_utf8_lossy(help).lines().any(|line| {
        // Only inspect the option declarations, where a short alias can
        // precede the long option. Prose can mention an unsupported flag.
        line.split_ascii_whitespace()
            .take_while(|word| word.starts_with('-'))
            .any(|word| word.trim_end_matches(',').split('=').next() == Some(FLAG))
    })
}

async fn apply_endpoint(
    command: &mut tokio::process::Command,
    supported: bool,
    saved: Option<String>,
    list: impl FnOnce() -> Result<Vec<DeviceInfo>, OpenError> + Send + 'static,
) -> Option<OutputSelection> {
    use crate::sink::Saved;
    if !supported {
        return None;
    }
    let mut selection = OutputSelection {
        requested: saved,
        endpoint: None,
    };
    if let Some(saved) = selection
        .requested
        .as_deref()
        .filter(|s| !s.trim().is_empty())
    {
        match tokio::task::spawn_blocking(list).await {
            Ok(Ok(devices)) => match Saved::among(Some(saved), &devices) {
                Saved::Id(id) | Saved::Named { id, .. } => {
                    command.args([FLAG, id.as_str()]);
                    selection.endpoint = Some(id);
                }
                Saved::Default => {
                    log::info!("Saved Soloist output unavailable; using the Windows default")
                }
            },
            Ok(Err(error)) => {
                log::warn!(
                    "Could not enumerate Soloist outputs; using the Windows default. {error}"
                )
            }
            Err(_) => {
                log::warn!("Soloist output enumeration worker failed; using the Windows default")
            }
        }
    }
    Some(selection)
}

#[cfg(windows)]
async fn supports_endpoint(exe: &std::path::Path) -> bool {
    use std::time::Duration;
    let mut help = tokio::process::Command::new(exe);
    help.arg("--help")
        .stdin(std::process::Stdio::null())
        .creation_flags(0x08000000)
        .kill_on_drop(true);
    let Ok(Ok(output)) = tokio::time::timeout(Duration::from_secs(3), help.output()).await else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    advertises_endpoint(&output.stdout) || advertises_endpoint(&output.stderr)
}

#[cfg(windows)]
pub(super) async fn configure(
    command: &mut tokio::process::Command,
    saved: Option<String>,
) -> Option<OutputSelection> {
    let exe = std::path::Path::new(command.as_std().get_program());
    let supported = supports_endpoint(exe).await;
    apply_endpoint(command, supported, saved, fastframe_audio::output_devices).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastframe_audio::DeviceId;
    use tokio::process::Command;

    #[test]
    fn help_must_declare_the_exact_option() {
        assert!(advertises_endpoint(b"  --audio-device <device>\r\n"));
        assert!(advertises_endpoint(b"  -d, --audio-device=ID"));
        assert!(!advertises_endpoint(b"  --audio-device-list"));
        assert!(!advertises_endpoint(
            b"  --device-name NAME  See --audio-device"
        ));
    }

    #[tokio::test]
    async fn a_saved_id_or_old_name_passes_the_present_endpoint_id() {
        let list = || {
            Ok(vec![DeviceInfo {
                id: DeviceId::new("wasapi-id"),
                name: "Headset".into(),
                is_default: true,
            }])
        };
        for saved in ["wasapi-id", "Headset"] {
            let mut command = Command::new("soloist");
            let route = apply_endpoint(&mut command, true, Some(saved.into()), list)
                .await
                .unwrap();
            assert_eq!(route.requested.as_deref(), Some(saved));
            assert_eq!(route.endpoint.unwrap().as_str(), "wasapi-id");
            let args: Vec<_> = command.as_std().get_args().collect();
            assert_eq!(args, ["--audio-device", "wasapi-id"]);
        }
    }

    #[tokio::test]
    async fn missing_output_or_enumeration_failure_reports_fallback() {
        for list in [
            || Ok(Vec::new()),
            || Err(OpenError::NoDevice),
            || panic!("test worker failure"),
        ] {
            let mut command = Command::new("soloist");
            let route = apply_endpoint(&mut command, true, Some("saved-id".into()), list)
                .await
                .unwrap();
            assert!(route.fell_back(Some("saved-id")));
            assert!(!route.fell_back(Some("newer-choice")));
            assert_eq!(command.as_std().get_args().count(), 0);
        }
    }

    #[tokio::test]
    async fn unsupported_and_default_choices_skip_enumeration() {
        for (supported, saved) in [(false, Some("Headset")), (true, None), (true, Some(" "))] {
            let mut command = Command::new("soloist");
            let calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let worker_calls = calls.clone();
            let route = apply_endpoint(
                &mut command,
                supported,
                saved.map(str::to_owned),
                move || {
                    worker_calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    Ok(Vec::new())
                },
            )
            .await;
            assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
            assert_eq!(route.is_some(), supported);
            assert!(!route.is_some_and(|route| route.fell_back(saved)));
            assert_eq!(command.as_std().get_args().count(), 0);
        }
    }
}
