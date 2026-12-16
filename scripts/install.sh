#!/bin/sh
set -eu

REPO="${VUFF_REPO:-KelvinChung2000/vuff}"

log() { printf 'vuff-install: %s\n' "$*" >&2; }
die() { log "$*"; exit 2; }

require() {
  command -v "$1" >/dev/null 2>&1 || die "$1 is not on PATH. Install it and run the installer again."
}

fetch() { curl --fail --silent --show-error --location --output "$2" "$1"; }

detect_target() {
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64 | Linux-amd64)                  echo x86_64-unknown-linux-gnu ;;
    Linux-aarch64 | Linux-arm64)                 echo aarch64-unknown-linux-gnu ;;
    Darwin-x86_64)                               echo x86_64-apple-darwin ;;
    Darwin-arm64)                                echo aarch64-apple-darwin ;;
    MINGW*-x86_64 | MSYS*-x86_64 | CYGWIN*-x86_64) echo x86_64-pc-windows-msvc ;;
    *) die "no prebuilt binary for $(uname -s) $(uname -m). Build from source with cargo." ;;
  esac
}

latest_tag() {
  latest_url="$(curl --fail --silent --show-error --location --head --output /dev/null \
    --write-out '%{url_effective}' "https://github.com/$REPO/releases/latest")" \
    || die "could not read the latest release of $REPO. Set VUFF_VERSION to choose a release."
  case "$latest_url" in
    */releases/tag/*) echo "${latest_url##*/}" ;;
    *) die "$REPO has no published release." ;;
  esac
}

verify_checksum() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum -c "$1" >/dev/null
  else
    require shasum
    shasum -a 256 -c "$1" >/dev/null
  fi
}

main() {
  require curl

  target="$(detect_target)"
  case "$target" in
    *windows*) binary=vuff.exe extension=zip ;;
    *)         binary=vuff extension=tar.gz ;;
  esac

  version="${VUFF_VERSION:-$(latest_tag)}"
  tag="v${version#v}"
  install_dir="${VUFF_INSTALL_DIR:-$HOME/.local/bin}"
  archive="vuff-$tag-$target.$extension"
  url="https://github.com/$REPO/releases/download/$tag/$archive"

  mkdir -p "$install_dir"
  install_dir="$(cd "$install_dir" && pwd)"
  work_dir="$(mktemp -d "$install_dir/.vuff-install.XXXXXX")"
  trap 'rm -rf "$work_dir"' EXIT
  trap 'exit 130' INT TERM

  log "downloading $url"
  fetch "$url" "$work_dir/$archive" \
    || die "could not download $url. Check that release $tag exists and that its binaries are uploaded."

  if [ "${VUFF_SKIP_VERIFY:-}" != 1 ]; then
    fetch "$url.sha256" "$work_dir/$archive.sha256" || die "could not download $url.sha256."
    (cd "$work_dir" && verify_checksum "$archive.sha256") || die "the checksum of $archive does not match."
  fi

  case "$extension" in
    tar.gz) tar -xzf "$work_dir/$archive" -C "$work_dir" ;;
    zip)    require unzip; unzip -q "$work_dir/$archive" -d "$work_dir" ;;
  esac

  installed_version="$("$work_dir/$binary" --version)" \
    || die "the $target binary does not run on this system. Build from source with cargo or Nix."
  mv -f "$work_dir/$binary" "$install_dir/$binary"
  log "installed $installed_version to $install_dir/$binary"
}

main
