fn main() {
    #[cfg(feature = "vaapi")]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        let mut cc = cc::Build::new();
        println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
        if let Ok(ffmpeg) = std::env::var("FFMPEG_DIR") {
            cc.include(std::path::Path::new(&ffmpeg).join("include"));
        } else {
            let avutil = pkg_config::Config::new()
                .cargo_metadata(false)
                .probe("libavutil")
                .expect("FFmpeg headers are needed for Linux hardware decode");
            cc.includes(avutil.include_paths);
        }
        println!("cargo:rerun-if-changed=src/vulkan_decode.c");
        cc.file("src/vulkan_decode.c")
            .compile("kanto_vulkan_decode");
    }
}
