{ pkgs }:
let
  rust = pkgs.rust-bin.stable."1.97.0".default.override {
    extensions = [
      "rust-src"
      "clippy"
      "rustfmt"
    ];
    targets = [ "wasm32-unknown-unknown" ];
  };
  # ARM64 is the device package; x86_64 runs the same application in the owned
  # hardware-accelerated Android emulator used for native acceptance.
  androidRust = rust.override { targets = [ "aarch64-linux-android" "x86_64-linux-android" ]; };
  dx = pkgs.stdenvNoCC.mkDerivation {
    pname = "dioxus-cli";
    version = "0.7.10";
    src = pkgs.fetchurl {
      url = "https://github.com/DioxusLabs/dioxus/releases/download/v0.7.10/dx-x86_64-unknown-linux-gnu.tar.gz";
      hash = "sha256-Q2Pk7So/Hrf0040tWa7VnOQyccRMFrQl6SyJpkdh++c=";
    };
    sourceRoot = ".";
    nativeBuildInputs = [ pkgs.autoPatchelfHook ];
    buildInputs = [
      pkgs.stdenv.cc.cc
      pkgs.openssl
      pkgs.zlib
    ];
    installPhase = "install -Dm755 dx $out/bin/dx";
  };
  tailwind = pkgs.tailwindcss_4.overrideAttrs (_: {
    version = "4.1.5";
    src = pkgs.fetchurl {
      url = "https://github.com/tailwindlabs/tailwindcss/releases/download/v4.1.5/tailwindcss-linux-x64";
      hash = "sha256-nSWKd4bCL4VyrqIO01hI+MvvHQYnfk5rl62FYf/CHgc=";
    };
  });
  nativeTools = with pkgs; [
    pkg-config
    cmake
    gnumake
    clang
    libclang
    python3
    git
    curl
    zip
    unzip
    patchelf
  ];
  # WebKitGTK 2.54.1 crashes when GTK reports unavailable clipboard targets.
  # Keep the upstream 2.54 stable-branch fix until the pinned release includes it.
  webkit = pkgs.webkitgtk_4_1.overrideAttrs (old: {
    patches = (old.patches or [ ]) ++ [ ./packaging/patches/webkitgtk-empty-clipboard.patch ];
  });
  libraries = with pkgs; [
    openssl
    zlib
    fontconfig
    alsa-lib
    gtk3
    libsoup_3
    libxkbcommon
    xdotool
  ];
  # GPUI (native desktop app) windowing, GPU and text libraries. Only the linux
  # shell builds it; the other shells are unchanged.
  gpuiLibraries = with pkgs; [
    wayland
    vulkan-loader
    libxcb
    libx11
    libxcursor
    libxrandr
    libxi
    freetype
  ];
  sdk =
    (pkgs.androidenv.composeAndroidPackages {
      platformVersions = [ "34" ];
      buildToolsVersions = [
        "34.0.0"
        "35.0.0"
      ];
      includeNDK = true;
      ndkVersions = [ "28.2.13676358" ];
      includeEmulator = false;
    }).androidsdk;
  # Flutter's Android plugins compile against newer platforms and build tools
  # than the Dioxus shell's SDK, so the Flutter shell composes its own set.
  flutterSdk =
    (pkgs.androidenv.composeAndroidPackages {
      platformVersions = [
        "34"
        "35"
        "36"
      ];
      buildToolsVersions = [
        "34.0.0"
        "35.0.0"
        "36.0.0"
      ];
      includeNDK = true;
      ndkVersions = [ "28.2.13676358" ];
      # A Flutter plugin builds native code with CMake; the SDK is read-only, so it must come from Nix.
      cmakeVersions = [ "3.22.1" ];
      includeEmulator = false;
    }).androidsdk;
  flutterNdkBin = "${flutterSdk}/libexec/android-sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin";
in
{
  linux = pkgs.mkShell {
    packages = [
      rust
      dx
      tailwind
      # The official Claude SDK wheel lock and installer target CPython 3.11.
      pkgs.python311
      # Packaged WebView acceptance uses real input, screenshots and clipboard.
      pkgs.xvfb-run
      pkgs.dbus
      pkgs.xdotool
      pkgs.xclip
      pkgs.imagemagick
      pkgs.mesa
      pkgs.dejavu_fonts
      # Browser audio: pulseaudio serves one private sink per session and parecord
      # records it. The browser helper's pinned Python packages are in
      # backend/runtime/src/execution/browser/requirements.txt.
      pkgs.pulseaudio
      # Bot sandbox: shell commands run under bubblewrap (the sandbox tests need bwrap).
      pkgs.bubblewrap
    ]
    ++ nativeTools;
    buildInputs = libraries ++ [ webkit ] ++ gpuiLibraries;
    LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath gpuiLibraries;
    KANTO_CAPTURE_VULKAN_ICD = "${pkgs.mesa}/share/vulkan/icd.d/lvp_icd.x86_64.json";
    LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
    # GCC's COLLECT_GCC_OPTIONS exceeds its single-variable limit with GTK's
    # large header closure plus Rust's library list. Clang has no such limit.
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER = "${pkgs.clang}/bin/clang";
    TAILWIND = "${tailwind}/bin/tailwindcss";
    KANTO_DX = "${dx}/bin/dx";
  };
  web = pkgs.mkShell {
    packages = [
      rust
      dx
      tailwind
    ]
    ++ nativeTools;
    buildInputs = [
      pkgs.openssl
      pkgs.zlib
    ];
    LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
    TAILWIND = "${tailwind}/bin/tailwindcss";
    KANTO_DX = "${dx}/bin/dx";
  };
  android = pkgs.mkShell {
    packages = [
      androidRust
      dx
      tailwind
      sdk
      pkgs.jdk21
    ]
    ++ nativeTools;
    # dx's host asset collector does not run GTK. Android renders with its
    # system WebView, so its host tools need not build the Linux-only repair.
    buildInputs = libraries ++ [ pkgs.webkitgtk_4_1 ];
    JAVA_HOME = "${pkgs.jdk21}";
    ANDROID_HOME = "${sdk}/libexec/android-sdk";
    ANDROID_SDK_ROOT = "${sdk}/libexec/android-sdk";
    ANDROID_NDK_HOME = "${sdk}/libexec/android-sdk/ndk/28.2.13676358";
    ANDROID_NDK_ROOT = "${sdk}/libexec/android-sdk/ndk/28.2.13676358";
    CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER = "${pkgs.clang}/bin/clang";
    CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = "${sdk}/libexec/android-sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android24-clang";
    CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER = "${sdk}/libexec/android-sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin/x86_64-linux-android24-clang";
    CC_aarch64_linux_android = "${sdk}/libexec/android-sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin/aarch64-linux-android24-clang";
    CC_x86_64_linux_android = "${sdk}/libexec/android-sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin/x86_64-linux-android24-clang";
    AR_aarch64_linux_android = "${sdk}/libexec/android-sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ar";
    AR_x86_64_linux_android = "${sdk}/libexec/android-sdk/ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ar";
    LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
    TAILWIND = "${tailwind}/bin/tailwindcss";
    KANTO_DX = "${dx}/bin/dx";
  };
  flutter = pkgs.mkShell {
    packages = [
      androidRust
      pkgs.flutter
      pkgs.flutter_rust_bridge_codegen
      # The codegen expands macros with cargo-expand; the shell provides it so
      # the codegen does not compile it on every run.
      pkgs.cargo-expand
      flutterSdk
      pkgs.jdk21
    ]
    ++ nativeTools;
    buildInputs = [
      pkgs.openssl
      pkgs.zlib
    ];
    LIBCLANG_PATH = "${pkgs.libclang.lib}/lib";
    JAVA_HOME = "${pkgs.jdk21}";
    ANDROID_HOME = "${flutterSdk}/libexec/android-sdk";
    ANDROID_SDK_ROOT = "${flutterSdk}/libexec/android-sdk";
    ANDROID_NDK_HOME = "${flutterSdk}/libexec/android-sdk/ndk/28.2.13676358";
    ANDROID_NDK_ROOT = "${flutterSdk}/libexec/android-sdk/ndk/28.2.13676358";
    CARGO_TARGET_AARCH64_LINUX_ANDROID_LINKER = "${flutterNdkBin}/aarch64-linux-android24-clang";
    CARGO_TARGET_X86_64_LINUX_ANDROID_LINKER = "${flutterNdkBin}/x86_64-linux-android24-clang";
    CC_aarch64_linux_android = "${flutterNdkBin}/aarch64-linux-android24-clang";
    CC_x86_64_linux_android = "${flutterNdkBin}/x86_64-linux-android24-clang";
    AR_aarch64_linux_android = "${flutterNdkBin}/llvm-ar";
    AR_x86_64_linux_android = "${flutterNdkBin}/llvm-ar";
  };
}
