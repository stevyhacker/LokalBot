use lokalbot_core::LibraryPaths;
use lokalbot_speech::models;

fn main() -> anyhow::Result<()> {
    let mut args = std::env::args().skip(1);
    let root = args
        .next()
        .ok_or_else(|| anyhow::anyhow!("usage: models <library root> [--finish]"))?;
    let finish = args.next().as_deref() == Some("--finish");
    let paths = LibraryPaths::new(root);
    for model in models::all() {
        if finish
            && models::model_dir(&paths, model).is_dir()
            && !models::is_installed(&paths, model)
        {
            match models::finish_install(&paths, model) {
                Ok(()) => println!("installed {}", model.id),
                Err(error) => println!("{}: {error:#}", model.id),
            }
        }
        let list = models::downloads(&paths, model);
        let first = &list[0];
        println!(
            "{:<28} {:<30} {:>11} B  {}  {}  {}",
            model.id,
            model.display_name,
            model.size_bytes(),
            if models::is_installed(&paths, model) {
                "installed"
            } else {
                "missing  "
            },
            &first.sha256[..12],
            first.url
        );
    }
    Ok(())
}
