use std::path::PathBuf;
use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let Some(pid) = args.next().and_then(|a| a.to_str()?.parse().ok()) else {
        eprintln!("usage: architect-inject <claude pid> [hook dll]");
        return ExitCode::from(2);
    };
    let dll = args.next().map(PathBuf::from).unwrap_or_else(|| {
        std::env::current_exe()
            .unwrap_or_default()
            .with_file_name("architect_voice_hook.dll")
    });
    match architect_injector::inject(pid, &dll) {
        Ok(outcome) => {
            println!("{outcome:?}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
