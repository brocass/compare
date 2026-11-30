# Maintainer: Compare
# Builds and installs Compare on Arch-based systems (such as Omarchy).
#   cd app && makepkg -f --noconfirm && sudo pacman -U compare-1.0.0-1-x86_64.pkg.tar.zst
pkgname=compare
pkgver=1.0.0
pkgrel=1
pkgdesc="Compare - a Beyond Compare style folder, text, hex and media comparison tool"
arch=('x86_64')
license=('custom')
depends=('libxkbcommon' 'wayland' 'libx11' 'libxcursor' 'libxrandr' 'libxi' 'mesa')
makedepends=('rust')
options=('!debug')
source=()
sha256sums=()

build() {
  cd "$startdir"
  CARGO_TARGET_DIR="$srcdir/target" cargo build --release --locked
}

package() {
  install -Dm755 "$srcdir/target/release/compare-app" "$pkgdir/usr/bin/compare"
  install -Dm644 "$startdir/package/compare.desktop" "$pkgdir/usr/share/applications/compare.desktop"
  for s in 16 32 48 64 128 256 512; do
    install -Dm644 "$startdir/assets/icons/hicolor/compare-$s.png" "$pkgdir/usr/share/icons/hicolor/${s}x${s}/apps/compare.png"
  done
}
