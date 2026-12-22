fn main() -> Result<(), String> {
    let mut args = std::env::args_os().skip(1);
    let path = args.next().ok_or("Pass a trusted plugin library path")?;
    let invocation = match args.next() {
        None => None,
        Some(flag) if flag == "--invoke" => {
            let id = args
                .next()
                .ok_or("Pass a command ID")?
                .to_str()
                .ok_or("Invalid command ID")?
                .parse::<u32>()
                .map_err(|_| "Invalid command ID")?;
            let data = args
                .next()
                .unwrap_or_default()
                .into_string()
                .map_err(|_| "Payload must be UTF-8")?;
            if args.next().is_some() {
                return Err("Unexpected arguments".into());
            }
            Some((id, data))
        }
        Some(_) => return Err("Use --invoke ID [TEXT]".into()),
    };
    // The caller explicitly selects and trusts this native library.
    let mut plugin = unsafe { gana_plugins::Plugin::load(std::path::Path::new(&path))? };
    println!("{}", plugin.name());
    for (id, name) in plugin.commands() {
        println!("{id}: {name}");
    }
    if let Some((id, data)) = invocation {
        plugin.invoke(id, data.as_bytes())?;
    }
    for message in plugin.drain_logs() {
        println!("{message}");
    }
    Ok(())
}
