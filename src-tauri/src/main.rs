#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    let args: Vec<String> = std::env::args_os()
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    // Never start a GUI, an MCP process, or a second instance for a
    // management command, including malformed attempts to pass a code.
    if args
        .iter()
        .skip(1)
        .any(|arg| arg.starts_with("--pair-stdin") || arg.starts_with("--change-address"))
    {
        let exit_code = match &args[1..] {
            [mode, address] if mode == "--pair-stdin" || mode == "--change-address" => {
                seven_paws_lib::manage_connection(address, mode == "--pair-stdin")
            }
            _ => 2,
        };
        std::process::exit(exit_code);
    }
    if args.iter().any(|argument| argument == "--mcp") {
        seven_paws_lib::run_mcp_stdio();
        return;
    }
    #[cfg(windows)]
    if let Some(index) = args.iter().position(|argument| argument == "--wait-pid") {
        if let Some(process_id) = args
            .get(index + 1)
            .and_then(|value| value.parse::<u32>().ok())
        {
            seven_paws_lib::wait_for_process_exit(process_id);
            seven_paws_lib::run_after_restart();
            return;
        }
    }
    seven_paws_lib::run()
}
