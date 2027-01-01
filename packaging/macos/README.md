# The Mac app

`scripts/make-mac-app.sh` builds `Echea.app` and a disk image from what is in this folder.

| File | What it is |
|---|---|
| `Info.plist` | What macOS needs to know about the app, such as its name |
| `Echea.icon` | The light and dark icons for macOS 26, as an Icon Composer document |
| `Echea.icns` | The icon for older macOS, which can show only one. It is the dark one |
| `icon-light.svg`, `icon-dark.svg` | Drawings of both, for documents and for making `Echea.icns` |
| `window-layout` | Where Finder puts the app and the Applications folder when the disk image opens. It is a `.DS_Store` file |

macOS 26 shows the light icon unless someone chooses dark icons in System Settings, under Appearance.

Packing `Echea.icon` needs Xcode. Without it, the script makes an app with only the dark icon, which is fine for trying things out but not for publishing.

## Changing the icon

1. Edit `Echea.icon` in Icon Composer, and both drawings to match.
2. Save `icon-dark.svg` as PNGs with a clear background, at 16, 32, 64, 128, 256, 512 and 1024 pixels, in a folder called `Echea.iconset`. Name them as `man iconutil` describes.
3. Run `iconutil --convert icns --output packaging/macos/Echea.icns Echea.iconset`.

The website's icon, `website/public/icon.svg`, shows the same picture, so change that too.
