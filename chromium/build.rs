fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        for file in ["channel.mm", "media.mm", "media.h"] {
            println!("cargo:rerun-if-changed=src/mac/{file}");
        }
        cc::Build::new()
            .cpp(true)
            .std("c++20")
            .flag("-fobjc-arc")
            .flag("-fblocks")
            .files(["src/mac/channel.mm", "src/mac/media.mm"])
            .compile("kanto_mac_media");
        for framework in [
            "Foundation",
            "IOSurface",
            "CoreVideo",
            "CoreMedia",
            "VideoToolbox",
            "CoreFoundation",
        ] {
            println!("cargo:rustc-link-lib=framework={framework}");
        }
        println!("cargo:rustc-link-lib=bsm");
        return;
    }
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("linux") {
        return;
    }

    println!("cargo:rerun-if-changed=src/native/encoder.c");
    let mut build = cc::Build::new();
    let mut libraries = Vec::new();
    for library in ["libavcodec", "libavutil", "libva"] {
        let package = pkg_config::Config::new()
            .cargo_metadata(false)
            .probe(library)
            .unwrap_or_else(|error| panic!("Linux browser encoding requires {library}: {error}"));
        build.includes(package.include_paths);
        for directory in package.link_paths {
            println!("cargo:rustc-link-search=native={}", directory.display());
        }
        libraries.extend(package.libs);
    }
    build.file("src/native/encoder.c").compile("kanto_encoder");
    // With --as-needed the shim must precede the shared libraries it uses.
    for library in libraries {
        println!("cargo:rustc-link-lib={library}");
    }
}
