# OBSBOT Meet SE Control for Linux

Adjust your OBSBOT Meet SE from a GTK4 desktop app. Change exposure, white balance, focus, and zoom, or configure Meet SE features such as AI auto framing and hand gestures. The app sends settings to the camera without starting video capture, so you can view the results in your usual video app.

This independent community project uses Rust and Libadwaita for the interface and C and C++ for Linux V4L2 and USB Video Class (UVC) controls. It communicates with the camera directly through the Linux driver.

## Install the Ubuntu package

Download the `.deb` for your system from [GitHub Releases](https://github.com/abdulloh404/obsbot-meet-se/releases/latest). The packages are built on Ubuntu 22.04 for Intel and AMD 64-bit systems (`amd64`) and 64-bit ARM systems (`arm64`). To see which file to download, run `dpkg --print-architecture`.

Run this command from the directory where you downloaded the v1.0.0 package.

```sh
sudo apt install "./obsbot-meet-se_1.0.0_$(dpkg --print-architecture).deb"
```

Open **OBSBOT Meet SE** from the app menu or run `/usr/bin/obsbot-meet-se`. You can remove the package with `sudo apt remove obsbot-meet-se`.

## Build from source on Ubuntu

You need Rust and Cargo 1.92 or newer, GTK 4.6 or newer, and Libadwaita 1.1 or newer. If you need a newer Rust toolchain, follow the [Rust installation guide](https://www.rust-lang.org/tools/install).

```sh
sudo apt install build-essential git pkg-config libgtk-4-dev libadwaita-1-dev linux-libc-dev
git clone https://github.com/abdulloh404/obsbot-meet-se.git
cd obsbot-meet-se
make install
```

Run `make install` as your desktop user. It installs the executable in `~/.local/bin` and the launcher in `~/.local/share/applications`. Open **OBSBOT Meet SE** from the app menu or run `~/.local/bin/obsbot-meet-se`.

To run from the source checkout, use `make build` and then `./target/release/obsbot-meet-se`.

## Adjust your camera

1. Connect the camera and choose it under **Video device**. Select **Refresh** to scan for cameras again and reload their settings.
2. Pick a tab and change a setting. The app sends changes to the camera as you edit.
3. Select **Apply** to keep the tab's changes or **Cancel** to restore the previous values. **Reset defaults** previews the app's bundled defaults for matching V4L2 controls. Apply or cancel pending edits before you switch cameras, refresh, or close the window. [Bundled defaults](default.ini)

On desktops with StatusNotifierItem support, the app stays available in the system tray when you close its window. Use **Open Settings** to bring it back or **Quit** to exit.

## Available controls

| Tab | Controls |
| --- | --- |
| **Image** | Brightness, contrast, exposure, white balance, and related image settings. |
| **Lens & framing** | Focus, zoom, pan, and tilt where the driver exposes them. |
| **Other controls** | Additional controls reported by the camera driver. |
| **OBSBOT** | AI auto framing, field of view, HDR, face exposure and focus, mirror, hand gestures, microphone settings, sleep, and the status light. |

The first three tabs also work with other V4L2 cameras. They show the controls your device reports, with ranges and defaults in the tooltips. The **OBSBOT** tab checks for the Meet SE (`3564:fefe`) and its UVC extension. The camera firmware determines which values it accepts.

## Troubleshooting

- **Camera missing or permission denied.** Reconnect the camera and select **Refresh**. Check that your user can read and write the selected `/dev/video*` device. On Ubuntu, install the optional `v4l-utils` package to run `v4l2-ctl --list-devices` and see the device nodes.
- **Manual control is disabled.** Turn off the corresponding automatic mode, such as auto exposure or autofocus, and apply the change before adjusting the manual control.
- **The OBSBOT tab reports an error.** Check that the selected device is the Meet SE. Read the message in the tab and check the camera firmware version under **Device information** if it is available.

When reporting a problem, include your Linux distribution, camera model and firmware version if known, the setting you tried to change, and the exact error. [Report an issue](https://github.com/abdulloh404/obsbot-meet-se/issues)

## References

- [OBSBOT Meet SE user manual](https://resource-cdn.obsbothk.com/download/obsbot-meet-se/manual/OBSBOTMeetSEUserManual_ENv1.0.pdf)
- [Linux V4L2 control discovery](https://docs.kernel.org/userspace-api/media/v4l/vidioc-queryctrl.html)
- [Linux UVC extension-unit control API](https://docs.kernel.org/userspace-api/media/drivers/uvcvideo.html)
- [ObsVision for OBSBOT Meet SE on Linux](https://github.com/vrm-infra/obsbot-vision)
