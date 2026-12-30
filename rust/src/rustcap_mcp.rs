fn main() -> anyhow::Result<()> {
    let files: Vec<_> = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();
    rustcap::automation::run(&files)
}
