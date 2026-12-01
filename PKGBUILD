# Maintainer: Compare
# Builds and installs Compare on Arch-based systems (such as Omarchy).
#   cd app && makepkg -f --noconfirm && sudo pacman -U compareapp-1.0.5-1-x86_64.pkg.tar.zst
pkgname=compareapp
pkgver=1.0.5
pkgrel=1
pkgdesc="Compareapp - a Beyond Compare style folder, text, hex and media comparison tool"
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
  install -Dm755 "$srcdir/target/release/compare-app" "$pkgdir/usr/bin/compareapp"
  install -Dm644 "$startdir/package/compareapp.desktop" "$pkgdir/usr/share/applications/compareapp.desktop"
  for s in 16 32 48 64 128 256 512; do
    install -Dm644 "$startdir/assets/icons/hicolor/compareapp-$s.png" "$pkgdir/usr/share/icons/hicolor/${s}x${s}/apps/compareapp.png"
  done
}
