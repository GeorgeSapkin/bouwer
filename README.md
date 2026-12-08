<p align="center">
<img src="assets/logo.svg" width="200">

<h1 align="center">Bouwer</h1>

<p align="center">
  <a href="https://github.com/GeorgeSapkin/bouwer/actions/workflows/build.yml?query=branch%3Amain">
    <img src="https://github.com/georgesapkin/bouwer/actions/workflows/build.yml/badge.svg?branch=main" alt="build status"></a>
  <a href="https://github.com/GeorgeSapkin/bouwer/blob/main/LICENSE">
    <img src="https://img.shields.io/github/license/georgesapkin/bouwer" alt="license"></a>
</p>

</p>

Bouwer is a simple desktop interface for building customized OpenWrt firmware
images using the official image builders and package repositories.

Bouwer means builder in Dutch.

## Features

- Allows easy configuration of installed packages, setting the size of the root
  filesystem, disabling unwanted services, and including a filesystem overlay
  with your custom files.
- Uses official OpenWrt image builder images (via Podman or Docker).
- Stores and loads your build configurations as presets, making it easy to reuse
  settings for newer OpenWrt versions.
- Caches OpenWrt profile metadata, packages, and image builders to speed up
  subsequent operations.
- Fetches package lists from actual devices via SSH. Supports both apk and opkg.
- Manages downloaded image builders and allows removing them from within the
  app.
- Supports OpenWrt version 21.02 and above, including release candidates.
- Imports owut / Attended SysUpgrade JSON requests ("Load owut request") as build settings, resolving board, version, packages, and rootfs size; server-side fields (rebuilders, hashes) are ignored. Imports are additive: installed packages are ensured, and only conflicting defaults the payload shadows (e.g. `dnsmasq` shadowed by `dnsmasq-full`) are uninstalled — unlike presets, which define the exact set. Packages from custom feeds are kept as-is but must exist in the builder's feeds at build time; delete them from the package list if the build cannot resolve them.

## Requirements

A working internet connection.

A working installation of [Podman](https://podman.io/docs/installation) or
[Docker](https://www.docker.com/products/docker-desktop/). Bouwer uses these
container engines to run OpenWrt image builder containers. On Linux use your
package manager, on macOS - e.g. Homebrew (`brew install podman`), on Windows -
the official websites to install either of them.

Additionally, on Linux, Docker must be accessible _without_ super user
privileges, by e.g. adding your user to the `docker` group.

On macOS, a running Podman machine and Docker Desktop are detected
automatically. For any other setup, point `DOCKER_HOST` at the right socket
when starting Bouwer, e.g.
`open --env DOCKER_HOST=unix:///path/to/socket -a Bouwer`. Podman 6 no longer
supports Intel Macs, so use Podman 5.8 there.

1 to 3 gigabytes of free disk space for each target and free disk space for the
firmware images. On macOS and Windows, image builder images are stored as part
of Podman or Docker VMs, so you need to account for that when allocating space
for them.

Modern Linux, Windows running on x86/64, and macOS running on Apple silicon
(aarch64) are supported. Builds for Intel Macs (x86/64) are provided as well,
but have seen less testing.

## Installation

Download prebuilt binaries from the [release page](https://github.com/GeorgeSapkin/bouwer/releases).

On macOS, open the disk image and drag Bouwer to the Applications folder. The
app is not notarized, so macOS blocks it on the first launch. Allow it in
_System Settings_ > _Privacy & Security_ > _Open Anyway_, or remove the
quarantine attribute:

```bash
xattr -dr com.apple.quarantine /Applications/Bouwer.app
```

## Usage

> [!IMPORTANT]
>
> Bouwer _must not_ be run with super user or administrator privileges.

> [!NOTE]
>
> Ensure Podman or Docker is running _before_ starting Bouwer.

The UI is self-explanatory with some elements having tooltips on hover.

![Bouwer](assets/screenshot.png "Bouwer")

After you select a version and a profile, if the relevant image builder has
not been cached yet, you can download it by clicking the _Download image
builder_ button.

Once an image builder is downloaded, you can customize the firmware and press
_Build firmware_. When done, click _Open build folder_ to locate your
freshly-built firmware images.

You can load the package list from a device via SSH by clicking the _Fetch
package list_ button in _General settings_. The device must match the selected
profile.

You can save your customizations using _Save preset_ to be reused for later
builds.

> [!IMPORTANT]
>
> When setting the build folder, use a new one, that's not shared with any other
> applications, to avoid permission errors when mounting volumes in a container.

### Building from Source

You will need a [Rust toolchain](https://www.rust-lang.org/tools/install)
installed along with OS-specific
[Slint dependencies](https://github.com/slint-ui/slint/blob/master/docs/building.md).


1. **Clone the repository:**

   ```bash
   git clone https://github.com/georgesapkin/bouwer.git
   cd bouwer
   ```

2. **Build the application:**

   ```bash
   cargo build --release
   ```

The executable will be located in `target/release/`.

On macOS, [cargo-packager](https://github.com/crabnebula-dev/cargo-packager)
can then bundle it into `target/release/Bouwer.app`:

```bash
cargo install cargo-packager --locked
cargo packager --release --formats app
```

## Issues

- After loading a preset, the profile text box loses the visual focus indicator,
  even though it's focused.
- On Windows there's no ssh-agent, so SSH authentication is password-only.

## License

GNU General Public License v3.0 only

Copyright (C) 2026 George Sapkin
