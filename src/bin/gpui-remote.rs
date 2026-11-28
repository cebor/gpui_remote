//! `gpui-remote ctl ...`, `gpui-remote sheet ...`,
//! `gpui-remote install ...`, `gpui-remote help`.

use std::io::Write;

const USAGE: &str =
    "usage: gpui-remote ctl [--wait MS] [--keep-going] [--window N] <socket> <command> [args...] | -
       gpui-remote sheet [--cols N] [--labels a,b,c] [--max-width PX] OUT.png IN.png...
       gpui-remote install [--agent claude,omp] [--yes] [DIR]
       gpui-remote help";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.split_first() {
        Some((command, rest)) if command == "ctl" => gpui_remote::cli::ctl(rest),
        Some((command, rest)) if command == "sheet" => gpui_remote::cli::sheet(rest),
        Some((command, rest)) if command == "install" => gpui_remote::cli::install(rest),
        Some((command, [])) if command == "help" => {
            let _ = writeln!(std::io::stdout().lock(), "{}", gpui_remote::cli::help());
            0
        }
        _ => {
            eprintln!("{USAGE}");
            2
        }
    };
    std::process::exit(code);
}
