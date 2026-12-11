# OBSBOT Meet SE Control

A GTK4 and Libadwaita desktop control panel for the OBSBOT Meet SE on Linux. Rust runs the interface, C talks to the Linux video device, and C++ implements camera controls over V4L2 and the camera's UVC extension.

## Build and open

Use Rust 1.92 or later, GTK 4.6 and Libadwaita 1.1 development headers, Linux userspace headers, `pkg-config`, and C and C++17 compilers. On Ubuntu, the development packages are `libgtk-4-dev`, `libadwaita-1-dev`, `linux-libc-dev`, `pkg-config`, and `build-essential`.

```sh
cargo build
./target/debug/obsbot-meet-se
```

Run `make install` to build the release and install it for your user. The executable goes to `~/.local/bin/obsbot-meet-se` and the launcher goes to `~/.local/share/applications/`. Open **OBSBOT Meet SE** from your application menu.

The application menu, dock, and GTK window use the scalable SVG or the 512 × 512 PNG installed in the `hicolor` icon theme. The system tray chooses from 16, 22, 24, 32, 48, and 64 px images. On desktops with StatusNotifier support, closing the settings window leaves the tray icon available. Use it to reopen settings or choose **Quit** to exit.

Select the camera at the top of the window. Edits preview on the camera as you make them. Use **Apply** to keep that tab's changes or **Cancel** to restore its previous values. **Reset defaults** previews the supported values for that tab from `default.ini`. **Refresh** finds connected cameras again and reloads current settings after you resolve any pending changes. Run as a desktop user with access to the camera's `/dev/video*` node.

## Camera controls

- **Image**, **Lens & framing**, and **Other controls** show controls reported by the selected device, with the ranges and default values in the row tooltips. The camera can lock manual controls while their automatic modes are active. Apply the automatic mode change first to unlock them.
- **OBSBOT** uses the Meet SE's UVC extension on USB model `3564:fefe`. The application checks the extension on the selected camera and uses the Linux `uvcvideo` driver directly. No OBSBOT SDK or background service is required. The camera's firmware determines which settings it accepts. The panel includes AI framing, HDR, field of view, face exposure and focus, mirror, gestures, microphone settings, sleep, and the indicator light. HDR is available in supported modes up to 1080p at 60 fps.
- Other V4L2 cameras can use the standard control pages. The application works with camera controls without starting video capture.

## References

- [Linux V4L2 control discovery](https://docs.kernel.org/userspace-api/media/v4l/vidioc-queryctrl.html)
- [Linux UVC extension-unit control API](https://docs.kernel.org/userspace-api/media/drivers/uvcvideo.html)
- [OBSBOT Meet SE user manual](https://resource-cdn.obsbothk.com/download/obsbot-meet-se/manual/OBSBOTMeetSEUserManual_ENv1.0.pdf)
- [ObsVision for OBSBOT Meet SE on Linux](https://github.com/vrm-infra/obsbot-vision)
