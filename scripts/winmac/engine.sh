#!/usr/bin/env bash
# The AgentFox engine build on GitHub's Windows and macOS runners, in the steps
# winmac-browser.yml calls. A cold Firefox build can outlast one job (6 h), so "build" stops
# cleanly when its minutes run out and says so in WORK/state ("resume"); "pack" then keeps
# the source and objdir with their file times for the next job, which "unpack"s them and
# builds on from there.
#
# Bootstrap, build, package and the smokes run through agentfox/engine/scripts/build.sh,
# the same script the Linux builder uses, so every system's engine gets the same steps.
# They read agentfox/engine/mozconfig.windows or
# mozconfig.macos through MOZCONFIG: the engine's own mozconfig plus this system's options
# (Mozilla's bootstrap, sccache, and on Windows no launcher process).
#
# usage: engine.sh WORK prepare        the pinned source with every patch applied and
#                                      checked; a restored tree keeps its objdir and takes
#                                      only the changed files
#        engine.sh WORK bootstrap      Mozilla's toolchains for this source
#        engine.sh WORK build MINUTES  build, stopping after MINUTES; WORK/state:
#                                      done|resume|failed
#        engine.sh WORK pack FILE      source and objdir as one zstd tarball
#        engine.sh WORK unpack FILE    the reverse; removes FILE to free its space
#        engine.sh WORK package        the packaged engine, staged
#                                      in objdir/dist/agentfox
#        engine.sh WORK archive OUT    that package as OUT/engine.tar.gz, for the launch check
#        engine.sh WORK smoke          the BiDi pipe, adblock and ML-off smokes on the packaged
#                                      engine
set -euo pipefail
work=$1
step=$2

WINDOWS_PROFILE=(USERPROFILE HOMEDRIVE HOMEPATH APPDATA LOCALAPPDATA)

# GitHub starts Windows steps in Git's bash. The source steps need make, rsync and zstd
# from MSYS2 (setup-msys2, at MSYS2_ROOT); mach needs MozillaBuild's own shell.
if [[ $(uname -s) == MINGW* && -z ${KANTO_ENGINE_SHELL:-} ]]; then
  case $step in
    bootstrap | build | package)
      shell=/c/mozilla-build/msys2/usr/bin/bash.exe
      export MOZILLABUILD="C:\\mozilla-build\\"
      ;;
    *) shell=$(cygpath -u "$MSYS2_ROOT")/usr/bin/bash.exe ;;
  esac
  # A login shell may start elsewhere, so it gets this script's absolute path and the
  # directory to carry on in.
  self=$(cd "$(dirname "$0")" && pwd)/$(basename "$0")
  KANTO_ENGINE_CWD=$(cygpath -m "$PWD")
  # The login shell dropped the Windows profile variables Windows Python takes the home
  # folder from (mach reads it); they go along under other names and come back below.
  for name in "${WINDOWS_PROFILE[@]}"; do export "KANTO_SAVED_$name=${!name:-}"; done
  export KANTO_ENGINE_SHELL=1 KANTO_ENGINE_CWD CHERE_INVOKING=1 MSYS2_PATH_TYPE=inherit MSYSTEM=MSYS
  exec "$shell" -l "$(cygpath -m "$self")" "$@"
fi
if [[ -n ${KANTO_ENGINE_CWD:-} ]]; then cd "$KANTO_ENGINE_CWD"; fi
shift 2
arg=${1:-}
case "$(uname -s)" in
  MINGW* | MSYS*)
    os=windows
    work=$(cygpath -u "$work")
    if [[ -n $arg ]]; then arg=$(cygpath -u "$arg"); fi
    case $step in
      bootstrap | build | package)
        # MozillaBuild's tools and Python first, as its own profile puts them when its
        # start-shell.bat starts the shell (the installed profile does not, and the login
        # shell may not keep MOZILLABUILD), so mach finds python3.
        mozillabuild=/c/mozilla-build
        # shellcheck disable=SC1003 # the trailing backslash is part of the path
        export MOZILLABUILD='C:\mozilla-build\'
        PATH=$mozillabuild/bin:$mozillabuild/python3:$mozillabuild/python3/Scripts:$mozillabuild/msys2/ucrt64/bin:$PATH
        export PATH
        if ! python=$(command -v python3); then
          echo "MozillaBuild has no python3 in $mozillabuild/python3" >&2
          ls "$mozillabuild" "$mozillabuild/python3" >&2 || true
          exit 1
        fi
        echo "python3: $python"
        for name in "${WINDOWS_PROFILE[@]}"; do
          saved=KANTO_SAVED_$name
          if [[ -z ${!name:-} && -n ${!saved:-} ]]; then
            export "$name=${!saved}"
            echo "restored $name"
          fi
        done
        if [[ -z ${USERPROFILE:-} ]]; then
          USERPROFILE=$(cygpath -w "$HOME")
          export USERPROFILE
        fi
        echo "home for Python: $USERPROFILE"
        ;;
    esac
    ;;
  Darwin) os=macos ;;
  *)
    echo "engine.sh builds the engine on Windows and macOS; Linux builds on the builder" >&2
    exit 2
    ;;
esac
src=$work/source
state_tar_options=()
if [[ $os == windows ]]; then
  # The release mozconfig disables tests. The generated mozbase test staging
  # tree still has MSYS symlinks that conflict with files during extraction.
  state_tar_options+=(--exclude=source/objdir/_tests)
fi
engine=$(cd "$(dirname "$0")/../../agentfox/engine" && pwd)
build=$engine/scripts/build.sh
export AGENTFOX_ENGINE_SOURCE=$src
# A short temporary directory: sccache's socket lives there, and macOS limits a socket
# path to 104 bytes (the checkout's own .tmp is longer).
export AGENTFOX_ENGINE_TMPDIR=$work/tmp
mozbuild=${MOZBUILD_STATE_PATH:-$HOME/.mozbuild}
if [[ $os == windows ]]; then mozbuild=$(cygpath -u "$mozbuild"); fi
MOZCONFIG=$engine/mozconfig.$os
if [[ ! -f $MOZCONFIG ]]; then
  echo "no $MOZCONFIG: the engine tree has no $os build options" >&2
  exit 2
fi
# mach is Windows Python there and wants a drive path.
if [[ $os == windows ]]; then MOZCONFIG=$(cygpath -m "$MOZCONFIG"); fi
export MOZCONFIG
# mach's output as it comes, so a job log shows how far a step got.
export PYTHONUNBUFFERED=1
# Bootstrap's Dev Drive check asks PowerShell, which waits for a redirected stdin to
# close (it never does in a CI shell: the step hung for six hours). The runner's disk
# is no Dev Drive anyway. Every mach step also gets an empty stdin, so a prompt fails
# at once instead of waiting.
export MACH_HIDE_DEV_DRIVE_SUGGESTION=1

# What a prepared tree was made from. A restored tree with the same stamp needs nothing.
stamp() {
  cat "$engine/source.mk" "$engine/mozconfig" "$engine"/patches/*.patch |
    sha256sum | cut -d ' ' -f 1
}

# The staged package (mach package's objdir/dist/agentfox) and its program.
staged=$src/objdir/dist/agentfox
program() {
  local app
  case $os in
    windows)
      if [[ -f $staged/agentfox.exe ]]; then
        echo "$staged/agentfox.exe"
        return
      fi
      ;;
    macos)
      app=$(find "$staged" -maxdepth 1 -name '*.app' 2> /dev/null | head -n 1)
      if [[ -n $app && -f $app/Contents/MacOS/agentfox ]]; then
        echo "$app/Contents/MacOS/agentfox"
        return
      fi
      ;;
  esac
  echo "no packaged engine under $staged; run the package step first" >&2
  return 1
}

# What makes no sense in a browser Kanto starts and updates itself: Firefox's ping sender,
# its uninstaller and the files only its updater reads. The updater, crash reporter,
# maintenance service and default-browser agent are not built at all (mozconfig and
# mozconfig.windows). Firefox's ML features are off and download no models (owner,
# 2026-12-07), so libmozinference and the engine's own ONNX Runtime do not ship either;
# the engine mozconfigs stop building them (lane L2). Prints the file count before and
# after, and what went.
trim() {
  local browser=$1 exe='' before after app
  if [[ $os == windows ]]; then exe=.exe; fi
  before=$(find "$staged" -type f | wc -l)
  find "$staged" -type f \( -name "pingsender$exe" -o -name precomplete -o -name removed-files \
    -o -name update-settings.ini -o -name updater.ini -o -path '*/uninstall/helper.exe' \
    -o -iname '*mozinference*' -o -iname '*onnxruntime*' \) \
    -print -delete | sed "s|^$staged/|removed: |"
  find "$staged" -mindepth 1 -type d -empty -delete
  if [[ $os == macos ]]; then
    # A removed resource breaks the bundle's seal; a signed bundle is sealed again.
    app=${browser%/Contents/MacOS/*}
    if codesign -d "$app" 2> /dev/null; then
      codesign --force --sign - --preserve-metadata=identifier,entitlements,flags "$app"
    fi
  fi
  after=$(find "$staged" -type f | wc -l)
  echo "engine files: $before before trimming, $after after"
  if [[ -n ${GITHUB_STEP_SUMMARY:-} ]]; then
    echo "- engine on $os: $before files before trimming, $after after" >> "$GITHUB_STEP_SUMMARY"
  fi
}

# What a stopped build may leave running holds files open on Windows; the job ends them
# before it packs.
stop_build() {
  "$mozbuild/sccache/sccache" --stop-server > /dev/null 2>&1 || true
  if [[ $os == windows ]]; then
    for program in python.exe rustc.exe cargo.exe clang-cl.exe clang.exe lld-link.exe \
      link.exe mozmake.exe make.exe nsinstall.exe; do
      taskkill //F //IM "$program" > /dev/null 2>&1 || true
    done
  fi
}

case $step in
  prepare)
    want=$(stamp)
    if [[ -d $src/objdir && $(cat "$src/.agentfox-prepared" 2> /dev/null) == "$want" ]]; then
      echo "the restored source is already this commit's"
      exit 0
    fi
    # A restored tree keeps its objdir: the fresh source replaces only the files that
    # changed, so the next build recompiles just what they touch.
    target=$src
    if [[ -d $src/objdir ]]; then target=$work/fresh; fi
    make -C "$engine" prepare check-patches SOURCE_DIR="$target" DOWNLOAD_DIR="$work/downloads"
    rm -rf "$work/downloads"
    if [[ $target != "$src" ]]; then
      rsync -rlc --delete --exclude=/objdir --exclude=/.git "$target/" "$src/"
      rm -rf "$target"
    fi
    echo "$want" > "$src/.agentfox-prepared"
    ;;
  bootstrap)
    echo "== MOZCONFIG=$MOZCONFIG"
    cat "$MOZCONFIG"
    "$build" bootstrap < /dev/null
    ;;
  build)
    minutes=$arg
    if ((minutes < 10)); then
      echo "only $minutes minutes left; carrying on in the next job"
      echo resume > "$work/state"
      exit 0
    fi
    status=0
    # The engine alone; the package step comes after, so a failure there still leaves
    # this finished tree to pack.
    timeout --signal=INT --kill-after=5m "${minutes}m" "$build" compile < /dev/null || status=$?
    case $status in
      0) echo 'done' > "$work/state" ;;
      # Out of time: stopped by INT (124) or, five minutes later, by KILL (137).
      124 | 137)
        stop_build
        echo "the build ran out of this job's time; the next job carries on"
        echo resume > "$work/state"
        ;;
      # A compile error: the tree is still kept, so the fix rebuilds only what it touches.
      *)
        echo failed > "$work/state"
        exit "$status"
        ;;
    esac
    ;;
  pack)
    stop_build
    mkdir -p "$(dirname "$arg")"
    tar "${state_tar_options[@]}" -C "$work" -cf - source | zstd -T0 -3 -q -o "$arg"
    ls -l "$arg"
    ;;
  unpack)
    mkdir -p "$work"
    zstd -d -q -c "$arg" | tar "${state_tar_options[@]}" -C "$work" -xf -
    rm -f "$arg"
    ;;
  package)
    if [[ $os == macos ]]; then
      # The archive step takes the staged .app. Skip the disk image and its
      # second compression pass so the runtime bundle can be uploaded directly.
      "$build" build browser/installer/prepare-package < /dev/null
    else
      "$build" package < /dev/null
    fi
    program
    ;;
  archive)
    # The staged package, not mach package's zip or dmg. Windows unpacks to
    # agentfox/agentfox.exe, macOS to AgentFox.app.
    browser=$(program)
    trim "$browser"
    mkdir -p "$arg"
    case $os in
      windows) tar -C "$(dirname "$staged")" -czf "$arg/engine.tar.gz" "$(basename "$staged")" ;;
      macos)
        app=${browser%/Contents/MacOS/*}
        tar -C "$staged" -czf "$arg/engine.tar.gz" "$(basename "$app")"
        ;;
    esac
    ls -l "$arg"
    ;;
  smoke)
    browser=$(program)
    AGENTFOX_ENGINE_SMOKE_BINARY=$browser "$build" smoke bidi-pipe adblock ml-off < /dev/null
    ;;
  *)
    echo "unknown step $step" >&2
    exit 2
    ;;
esac