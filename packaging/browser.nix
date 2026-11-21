# Chromium and its isolated Playwright helper are one offline runtime input.
{ pkgs }:
let
  source = ../backend/runtime/src/execution/browser;
  wheels = builtins.fromJSON (builtins.readFile (source + "/wheels.json"));
  wheelhouse = pkgs.linkFarm "kanto-browser-wheels" (map (wheel: {
    name = wheel.filename;
    path = pkgs.fetchurl { inherit (wheel) url sha256; };
  }) wheels);
  buildPython = pkgs.python311.withPackages (python: [ python.pip ]);
in
pkgs.stdenv.mkDerivation {
  pname = "kanto-browser-toolchain";
  version = pkgs.chromium.version;
  dontUnpack = true;
  dontStrip = true;
  nativeBuildInputs = [ buildPython pkgs.autoPatchelfHook ];
  buildInputs = with pkgs; [ stdenv.cc.cc.lib zlib openssl ];
  installPhase = ''
    runHook preInstall
    mkdir -p "$out/bin" "$out/share/kanto-browser"
    ${buildPython}/bin/python3.11 -m venv --without-pip "$out/python"
    ${buildPython}/bin/python3.11 -m pip --python "$out/python/bin/python3.11" \
      --isolated install --no-compile --no-index --require-hashes --only-binary=:all: \
      --find-links ${wheelhouse} -r ${source}/requirements.lock
    driver_node="$out/python/lib/python3.11/site-packages/playwright/driver/node"
    test -x "$driver_node"
    rm "$driver_node"
    ln -s ${pkgs.nodejs_24}/bin/node "$driver_node"
    cp ${source}/kanto_browser_helper.py ${source}/requirements.lock "$out/share/kanto-browser/"
    cp -r ${source}/extension "$out/share/kanto-browser/extension"
    ln -s ${pkgs.chromium}/bin/chromium "$out/bin/chromium"
    ln -s ${pkgs.cage}/bin/cage "$out/bin/cage"
    ln -s ${pkgs.pulseaudio}/bin/pulseaudio "$out/bin/pulseaudio"
    ln -s ${pkgs.pulseaudio}/bin/parec "$out/bin/parec"
    ln -s ${pkgs.wf-recorder}/bin/wf-recorder "$out/bin/wf-recorder"
    ln -s ${pkgs.wlr-randr}/bin/wlr-randr "$out/bin/wlr-randr"
    runHook postInstall
  '';
  doInstallCheck = true;
  installCheckPhase = ''
    "$out/python/bin/python3.11" -I - <<'PY'
    import asyncio
    from playwright.async_api import async_playwright
    async def check():
        driver = await async_playwright().start()
        await driver.stop()
    asyncio.run(check())
    PY
  '';
  meta = {
    description = "Chromium and Playwright for Kanto";
    platforms = [ "x86_64-linux" ];
  };
}
