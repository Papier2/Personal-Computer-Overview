# RPM spec for a future COPR / local rpmbuild. Building an RPM works as a normal
# user (`rpmbuild -ba packaging/vantage.spec` with the source tarball in
# ~/rpmbuild/SOURCES); only *installing* an RPM needs root, so the supported
# no-root path stays ./install.sh. Untested on real Nobara yet.
Name:           vantage
Version:        0.1.0
Release:        1%{?dist}
Summary:        Desktop command center: system monitor, audio visualizer and music player
License:        MIT OR Apache-2.0
URL:            https://github.com/Papier2/Personal-Computer-Overview
Source0:        %{url}/archive/refs/heads/main.tar.gz#/%{name}-%{version}.tar.gz

ExclusiveArch:  x86_64 aarch64
BuildRequires:  cargo >= 1.88
BuildRequires:  rust >= 1.88
BuildRequires:  gcc clang pkgconf-pkg-config
BuildRequires:  libxkbcommon-devel libxkbcommon-x11-devel wayland-devel vulkan-loader-devel
BuildRequires:  libxcb-devel fontconfig-devel freetype-devel openssl-devel alsa-lib-devel
BuildRequires:  pipewire-devel dbus-devel
BuildRequires:  desktop-file-utils
Requires:       vulkan-loader
Recommends:     pulseaudio-utils
Recommends:     xdg-utils
Recommends:     power-profiles-daemon

%description
Vantage combines a btop-style system monitor, a CAVA-style audio visualizer and
a local music player in one compact GPU-rendered window for KDE Plasma, with a
mini-player, KDE desktop controls (volume, brightness, Wi-Fi, Bluetooth, power
profiles) and Steam game detection. Runs entirely as a normal user.

%prep
%autosetup -n Personal-Computer-Overview-main

%build
# Network access is needed for crates unless vendored (`cargo vendor`).
cargo build --release --locked

%install
install -Dm755 target/release/vantage %{buildroot}%{_bindir}/vantage
install -Dm644 packaging/vantage.desktop %{buildroot}%{_datadir}/applications/vantage.desktop
install -Dm644 packaging/vantage.svg %{buildroot}%{_datadir}/icons/hicolor/scalable/apps/vantage.svg

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/vantage.desktop

%files
%doc README.md
%{_bindir}/vantage
%{_datadir}/applications/vantage.desktop
%{_datadir}/icons/hicolor/scalable/apps/vantage.svg

%changelog
* Sat Dec 05 2026 Vantage contributors - 0.1.0-1
- Initial package
