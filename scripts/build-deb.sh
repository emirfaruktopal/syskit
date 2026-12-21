#!/usr/bin/env bash
# Builds target/debian/syskit_<version>_<arch>.deb. Run on the oldest Debian/Ubuntu
# release you want to support: the libc6 dependency is taken from the built binary.
set -euo pipefail

cd "$(dirname "$0")/.."

for tool in cargo dpkg-deb dpkg objdump; do
    command -v "$tool" >/dev/null || { echo "build-deb: missing required tool: $tool" >&2; exit 1; }
done

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
arch=$(dpkg --print-architecture)
maintainer=${DEB_MAINTAINER:-"$(git config user.name 2>/dev/null) <$(git config user.email 2>/dev/null)>"}
[[ -n "$version" ]] || { echo "build-deb: cannot read version from Cargo.toml" >&2; exit 1; }
[[ "$maintainer" != " <>" ]] || { echo "build-deb: set DEB_MAINTAINER=\"Name <email>\"" >&2; exit 1; }

cargo build --release --locked

binary=target/release/syskit
glibc=$(objdump -T "$binary" | grep -o 'GLIBC_[0-9.]*' | sed 's/GLIBC_//' | sort -uV | tail -n 1)
[[ -n "$glibc" ]] || { echo "build-deb: cannot determine required glibc version" >&2; exit 1; }

root=target/debian/syskit_${version}_${arch}
rm -rf "$root"
install -D -m 0755 "$binary" "$root/usr/bin/syskit"
install -D -m 0644 LICENSE "$root/usr/share/doc/syskit/copyright"
install -d "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<EOF
Package: syskit
Version: $version
Architecture: $arch
Maintainer: $maintainer
Depends: libc6 (>= $glibc)
Recommends: iproute2
Section: admin
Priority: optional
Installed-Size: $(du -sk --exclude=DEBIAN "$root" | cut -f1)
Description: Linux system administration toolkit
 Command-line tool that collects system, disk, network, service and log
 diagnostics with human-readable or JSON output.
EOF

dpkg-deb --root-owner-group --build "$root" "$root.deb"
echo "$root.deb"
