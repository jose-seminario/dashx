pub mod config;
pub mod editor;
pub mod ipc;
pub mod overlay;
pub mod renderer;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchMode {
    Daemon { open_editor_on_start: bool },
    Editor { pipe_name: Option<String> },
}

pub fn parse_launch_args<I, S>(args: I) -> LaunchMode
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut is_editor = false;
    let mut is_standby_flag = false;
    let mut pipe_name = None;
    let mut iter = args.into_iter();
    let _exe = iter.next();

    while let Some(arg) = iter.next() {
        match arg.as_ref() {
            "--editor" => is_editor = true,
            "--standby" => is_standby_flag = true,
            "--pipe" => {
                if let Some(val) = iter.next() {
                    pipe_name = Some(val.as_ref().to_string());
                }
            }
            _ => {}
        }
    }

    if is_editor {
        LaunchMode::Editor { pipe_name }
    } else {
        LaunchMode::Daemon {
            open_editor_on_start: !is_standby_flag,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launch_args_dispatch_daemon_standby_and_editor_modes() {
        assert_eq!(
            parse_launch_args(["dashx.exe"]),
            LaunchMode::Daemon {
                open_editor_on_start: true
            }
        );
        assert_eq!(
            parse_launch_args(["dashx.exe", "--standby"]),
            LaunchMode::Daemon {
                open_editor_on_start: false
            }
        );
        assert_eq!(
            parse_launch_args(["dashx.exe", "--editor", "--pipe", r"\\.\pipe\dashx-ipc-1"]),
            LaunchMode::Editor {
                pipe_name: Some(r"\\.\pipe\dashx-ipc-1".to_string())
            }
        );
    }
}
