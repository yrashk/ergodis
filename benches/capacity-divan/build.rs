fn main() {
    println!("cargo:rustc-check-cfg=cfg(has_cbc)");
    println!("cargo:rerun-if-changed=benches/cbc.c");
    let config = || {
        let mut config = pkg_config::Config::new();
        config.atleast_version("2.10");
        config
    };
    let Ok(cbc) = config().cargo_metadata(false).probe("cbc") else {
        return;
    };
    let result = cc::Build::new()
        .file("benches/cbc.c")
        .includes(&cbc.include_paths)
        .try_compile("capacity_cbc");
    if let Err(error) = result {
        println!("cargo:warning=Skipping direct CBC benchmark: {error}");
        return;
    }
    config()
        .probe("cbc")
        .expect("CBC was found before compilation");
    println!("cargo:rustc-cfg=has_cbc");
}
