fn main() {
    if zito::project::maybe_run_embedded() {
        return;
    }

    eprintln!("zito-runner is a runtime stub for compiled Zito applications.");
    std::process::exit(1);
}
