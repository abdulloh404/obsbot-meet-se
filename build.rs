fn main() {
    for path in [
        "native/device.c",
        "native/device.h",
        "native/camera.cpp",
        "native/camera.h",
        "native/obsbot.cpp",
        "native/obsbot.h",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }

    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .files(["native/camera.cpp", "native/obsbot.cpp"])
        .compile("camera");
    cc::Build::new()
        .file("native/device.c")
        .compile("video_device");
}
