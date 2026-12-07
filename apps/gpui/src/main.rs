fn main() {
    if let Err(error) = reco_gui::run() {
        eprintln!("failed to start RecoGUI: {error}");
        std::process::exit(1);
    }
}
