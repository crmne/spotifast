//! Output selection for Windows Soloist builds that accept a WASAPI endpoint ID.
use fastframe_audio::DeviceInfo;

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
    list: impl FnOnce() -> Option<Vec<DeviceInfo>> + Send + 'static,
) {
    use crate::sink::Saved;
    let Some(saved) = saved.filter(|s| supported && !s.trim().is_empty()) else {
        return;
    };
    let id = tokio::task::spawn_blocking(move || match Saved::among(Some(&saved), &list()?) {
        Saved::Id(id) | Saved::Named { id, .. } => Some(id),
        Saved::Default => None,
    })
    .await;
    if let Ok(Some(id)) = id {
        command.args([FLAG, id.as_str()]);
    }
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
) -> bool {
    let exe = std::path::Path::new(command.as_std().get_program());
    let supported = supports_endpoint(exe).await;
    apply_endpoint(command, supported, saved, || {
        fastframe_audio::output_devices().ok()
    })
    .await;
    supported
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
            Some(vec![DeviceInfo {
                id: DeviceId::new("wasapi-id"),
                name: "Headset".into(),
                is_default: true,
            }])
        };
        for saved in ["wasapi-id", "Headset"] {
            let mut command = Command::new("soloist");
            apply_endpoint(&mut command, true, Some(saved.into()), list).await;
            let args: Vec<_> = command.as_std().get_args().collect();
            assert_eq!(args, ["--audio-device", "wasapi-id"]);
        }
        let mut command = Command::new("soloist");
        apply_endpoint(&mut command, true, Some("unplugged".into()), list).await;
        apply_endpoint(&mut command, true, Some("Headset".into()), || None).await;
        assert_eq!(command.as_std().get_args().count(), 0);
    }

    #[tokio::test]
    async fn unsupported_and_default_choices_skip_enumeration() {
        for (supported, saved) in [(false, Some("Headset")), (true, None), (true, Some(" "))] {
            let mut command = Command::new("soloist");
            apply_endpoint(&mut command, supported, saved.map(str::to_owned), || {
                panic!("unexpected enumeration")
            })
            .await;
            assert_eq!(command.as_std().get_args().count(), 0);
        }
    }
}
