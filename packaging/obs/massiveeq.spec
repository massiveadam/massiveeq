# Built on the Open Build Service for Fedora and openSUSE. The source
# tarball comes from scripts/obs-source.sh and includes vendored crates,
# so the build runs offline. @VERSION@ is filled in by that script.
%global debug_package %{nil}

Name:           massiveeq
Version:        @VERSION@
Release:        0%{?dist}
Summary:        Device-aware system equalizer for PipeWire
License:        MIT
URL:            https://massiveeq.org
Source0:        %{name}-%{version}.tar.xz
ExclusiveArch:  x86_64 aarch64

BuildRequires:  cargo >= 1.92
BuildRequires:  rust >= 1.92
BuildRequires:  clang
BuildRequires:  gcc
BuildRequires:  gcc-c++
BuildRequires:  pkgconfig(gtk4) >= 4.18
BuildRequires:  pkgconfig(libadwaita-1) >= 1.7
BuildRequires:  pkgconfig(libpipewire-0.3) >= 1.2
BuildRequires:  pkgconfig(sndfile)
BuildRequires:  pkgconfig(samplerate)
%if 0%{?suse_version}
BuildRequires:  clang-devel
%else
BuildRequires:  clang-libs
%endif

Requires:       pipewire >= 1.2
Requires:       wireplumber
Requires:       curl
Recommends:     python3
Recommends:     pipewire-jack-audio-connection-kit
Suggests:       lsp-plugins-lv2

%description
MassiveEQ is a parametric equalizer for PipeWire desktops. Each output keeps
its own profile, with Equalizer APO, AutoEQ, Squiglink and REW imports,
measurements and targets, convolution and microphone processing.

%prep
%autosetup -p1

%build
cargo build --release --offline --locked \
  -p massiveeq -p massiveeqd -p massiveeq-tray -p massiveeqctl

%install
sh packaging/install-files.sh %{buildroot} %{_docdir}/%{name} %{_defaultlicensedir}/%{name}

%files
%license %{_defaultlicensedir}/%{name}/LICENSE
%doc %{_docdir}/%{name}
%{_bindir}/massiveeq
%{_bindir}/massiveeqd
%{_bindir}/massiveeq-tray
%{_bindir}/massiveeqctl
%{_bindir}/massiveeq-input
%dir %{_prefix}/lib/systemd
%dir %{_prefix}/lib/systemd/user
%{_prefix}/lib/systemd/user/massiveeq.service
%{_prefix}/lib/systemd/user/massiveeq-tray.service
%{_prefix}/lib/systemd/user/massiveeq-input.service
%dir %{_datadir}/dbus-1
%dir %{_datadir}/dbus-1/services
%{_datadir}/dbus-1/services/org.massiveeq.Service1.service
%{_datadir}/applications/org.massiveeq.MassiveEQ.desktop
%{_datadir}/metainfo/org.massiveeq.MassiveEQ.metainfo.xml
%{_datadir}/icons/hicolor/scalable/apps/org.massiveeq.MassiveEQ.svg
%{_datadir}/massiveeq

%changelog
