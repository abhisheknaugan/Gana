//! Build and query a disk-backed source catalog.
use gana_assets::{ContentKind, PagedContentCatalog};
use std::path::Path;

fn run() -> Result<(), String> {
    const USAGE: &str = "Usage: gana_catalog build ROOT INDEX | query INDEX TEXT [OFFSET LIMIT] [model|texture|audio]";
    let mut args = std::env::args_os().skip(1);
    let action = args.next().ok_or(USAGE)?;
    if action == "build" {
        let root = args.next().ok_or(USAGE)?;
        let index = args.next().ok_or(USAGE)?;
        if args.next().is_some() {
            return Err(USAGE.into());
        }
        PagedContentCatalog::build(Path::new(&root), Path::new(&index))?;
        let catalog = PagedContentCatalog::open(Path::new(&index))?;
        println!(
            "{} entries in {} pages",
            catalog.len(),
            catalog.page_count()
        );
    } else if action == "query" {
        let index = args.next().ok_or(USAGE)?;
        let query = args.next().ok_or(USAGE)?.into_string().map_err(|_| USAGE)?;
        let offset = args
            .next()
            .map(|s| {
                s.into_string()
                    .map_err(|_| USAGE)?
                    .parse::<usize>()
                    .map_err(|_| USAGE)
            })
            .transpose()?
            .unwrap_or(0);
        let limit = args
            .next()
            .map(|s| {
                s.into_string()
                    .map_err(|_| USAGE)?
                    .parse::<usize>()
                    .map_err(|_| USAGE)
            })
            .transpose()?
            .unwrap_or(30);
        let kind_arg = args
            .next()
            .map(|s| s.into_string().map_err(|_| USAGE))
            .transpose()?;
        let kind = match kind_arg.as_deref() {
            None => None,
            Some("model") => Some(ContentKind::Model),
            Some("texture") => Some(ContentKind::Texture),
            Some("audio") => Some(ContentKind::Audio),
            _ => return Err(USAGE.into()),
        };
        if args.next().is_some() {
            return Err(USAGE.into());
        }
        let mut catalog = PagedContentCatalog::open(Path::new(&index))?;
        for asset in catalog.search(&query, kind, offset, limit)? {
            println!(
                "{:?}\t{}\t{}",
                asset.kind,
                asset.bytes,
                asset.relative_path.display()
            );
        }
    } else {
        return Err(USAGE.into());
    }
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
