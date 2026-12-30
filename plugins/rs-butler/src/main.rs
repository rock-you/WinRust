// rs-butler                      stay resident: watch the machine, keep a ledger, act inside its allowlist (a logon task starts it)
// rs-butler --once [--json] [--ask]   one pass: read the machine, say what it would report (--ask: and what the model thinks); nothing is acted on
// rs-butler --status [-n N] [--json]   the state file and the ledger's tail
// rs-butler --doctor            is the setup usable: endpoint, model, event log, folders, cleaner, rules
// rs-butler --set k=v ...       write the butler section of config.json (endpoint, model, api_key_file, toast, ask_ai, auto_clean, ...)
// rs-butler --rules [--check]   list the rules file (--check: only what does not parse)
//
// What it does by itself: files in %TEMP% a week old go when a drive runs low (config "auto_clean"); a warning or an alarm
// goes to the ledger, as a toast, and to the model for a diagnosis; the model reviews the day at 03:30. The model's
// proposals are written down, never run. `rules.txt` adds tasks of the owner's own: every, at, on.
mod act;
mod boots;
mod brain;
mod cli;
mod detect;
mod evtlog;
mod exec;
mod history;
mod known;
mod ledger;
mod paths;
mod procs;
mod quant;
mod report;
mod rules;
mod run;
mod sample;
mod sched;
mod state;
mod text;
mod trend;

fn main() {
    winrust_common::crash::install("rs-butler");
    winrust_common::utf8_console();
    let args: Vec<String> = winrust_common::launch::args().skip(1).collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let code = if args.is_empty() {
        run::resident()
    } else if has("--once") {
        cli::once(has("--json"), has("--ask"))
    } else if has("--status") {
        cli::status(n_after(&args, "-n"), has("--json"))
    } else if has("--doctor") {
        cli::doctor()
    } else if has("--rules") {
        cli::show_rules(has("--check"))
    } else if has("--set") {
        let pairs: Vec<String> = args.iter().skip_while(|a| *a != "--set").skip(1).filter(|a| !a.starts_with("--")).cloned().collect();
        cli::set(&pairs)
    } else {
        eprintln!("{}", USAGE);
        2
    };
    std::process::exit(code);
}

const USAGE: &str = "rs-butler [--once [--json] [--ask] | --status [-n N] [--json] | --doctor | --set key=value... | --rules [--check]]";

fn n_after(args: &[String], flag: &str) -> usize {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok()).unwrap_or(30)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_count_after_a_flag_is_read() {
        let a = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(n_after(&a(&["--status", "-n", "5"]), "-n"), 5);
        assert_eq!(n_after(&a(&["--status", "-n"]), "-n"), 30);
        assert_eq!(n_after(&a(&["--status"]), "-n"), 30);
    }
}
