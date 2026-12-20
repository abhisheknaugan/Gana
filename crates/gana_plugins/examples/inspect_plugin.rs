fn main() -> Result<(), String> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("Pass a trusted plugin library path")?;
    // The caller explicitly selects and trusts this native library.
    let mut plugin = unsafe { gana_plugins::Plugin::load(std::path::Path::new(&path))? };
    println!("{}", plugin.name());
    let commands: Vec<_> = plugin
        .commands()
        .map(|(id, name)| (id, name.to_owned()))
        .collect();
    for (id, name) in commands {
        println!("{id}: {name}");
        plugin.invoke(id, &[])?;
    }
    for message in plugin.drain_logs() {
        println!("{message}");
    }
    Ok(())
}
