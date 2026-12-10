#include "obsbot.h"
#include "device.h"

#include <linux/usb/video.h>
#include <linux/uvcvideo.h>

#include <algorithm>
#include <array>
#include <cerrno>
#include <initializer_list>

namespace {
constexpr uint8_t extension_unit = 2;
constexpr uint8_t settings_selector = 6;
constexpr size_t report_size = 60;
using Report = std::array<uint8_t, report_size>;

constexpr size_t hdr_offset = 0x06;
constexpr size_t face_exposure_offset = 0x07;
constexpr size_t noise_reduction_offset = 0x08;
constexpr size_t sleep_offset = 0x09;
constexpr size_t auto_sleep_offset = 0x0a;
constexpr size_t face_focus_offset = 0x0d;
constexpr size_t microphone_in_sleep_offset = 0x10;
constexpr size_t mirror_offset = 0x13;
constexpr size_t auto_framing_offset = 0x18;
constexpr size_t microphone_auto_gain_offset = 0x19;
constexpr size_t status_light_offset = 0x21;
constexpr size_t microphone_distance_offset = 0x22;
constexpr size_t gesture_offset = 0x26;

struct GestureSettings {
    uint8_t framing;
    uint8_t style;
    uint8_t zoom;
    uint16_t ratio;
};

int query(int fd, uint8_t request, uint8_t *data, uint16_t size) {
    uvc_xu_control_query control{};
    control.unit = extension_unit;
    control.selector = settings_selector;
    control.query = request;
    control.size = size;
    control.data = data;
    return camera_device_ioctl(fd, UVCIOC_CTRL_QUERY, &control);
}

uint16_t read_le16(const uint8_t *data) {
    return static_cast<uint16_t>(data[0] | (data[1] << 8));
}

int read_state(int fd, Report &state) {
    return query(fd, UVC_GET_CUR, state.data(), state.size());
}

int write_setting(int fd, uint8_t command, std::initializer_list<uint8_t> payload) {
    Report report{};
    report[0] = command;
    report[1] = static_cast<uint8_t>(payload.size());
    std::copy(payload.begin(), payload.end(), report.begin() + 2);
    return query(fd, UVC_SET_CUR, report.data(), report.size());
}

GestureSettings read_gestures(const Report &state) {
    const auto bits = read_le16(state.data() + gesture_offset);
    return {
        static_cast<uint8_t>(bits & 1),
        static_cast<uint8_t>((bits >> 1) & 3),
        static_cast<uint8_t>((bits >> 3) & 1),
        static_cast<uint16_t>(bits >> 4),
    };
}

int write_gesture(int fd, uint32_t id, int32_t value) {
    Report state{};
    const int result = read_state(fd, state);
    if (result < 0) {
        return result;
    }

    // Firmware รับ gesture ทั้งชุด จึงอ่านค่าล่าสุดก่อนแก้เฉพาะช่องที่เลือก
    auto gesture = read_gestures(state);
    switch (id) {
    case OBSBOT_GESTURE_FRAMING:
        gesture.framing = static_cast<uint8_t>(value);
        break;
    case OBSBOT_GESTURE_FRAMING_STYLE:
        gesture.style = static_cast<uint8_t>(value);
        break;
    case OBSBOT_GESTURE_ZOOM:
        gesture.zoom = static_cast<uint8_t>(value);
        break;
    case OBSBOT_GESTURE_ZOOM_RATIO:
        gesture.ratio = static_cast<uint16_t>(value);
        break;
    default:
        return -EINVAL;
    }
    if (gesture.ratio < 100 || gesture.ratio > 400) {
        return -ERANGE;
    }
    return write_setting(fd, 0x20, {
        gesture.framing, gesture.style, gesture.zoom,
        static_cast<uint8_t>(gesture.ratio), static_cast<uint8_t>(gesture.ratio >> 8),
    });
}
}

int obsbot_probe(int fd) {
    uint8_t length[2]{};
    const int result = query(fd, UVC_GET_LEN, length, sizeof(length));
    if (result < 0) {
        return result;
    }
    if (read_le16(length) != report_size) {
        return -EOPNOTSUPP;
    }
    Report state{};
    return read_state(fd, state);
}

int obsbot_read(int fd, uint32_t id, int32_t *value) {
    if (!value) {
        return -EINVAL;
    }
    Report state{};
    const int result = read_state(fd, state);
    if (result < 0) {
        return result;
    }
    switch (id) {
    case OBSBOT_AUTO_FRAMING: *value = state[auto_framing_offset] != 0; break;
    case OBSBOT_FACE_EXPOSURE: *value = state[face_exposure_offset]; break;
    case OBSBOT_FACE_FOCUS: *value = state[face_focus_offset]; break;
    case OBSBOT_HDR: *value = state[hdr_offset]; break;
    case OBSBOT_MIRROR: *value = state[mirror_offset]; break;
    case OBSBOT_SLEEP:
        if (state[sleep_offset] != 1 && state[sleep_offset] != 3) {
            return -EOPNOTSUPP;
        }
        *value = state[sleep_offset] == 3;
        break;
    case OBSBOT_AUTO_SLEEP: *value = read_le16(state.data() + auto_sleep_offset); break;
    case OBSBOT_MICROPHONE_IN_SLEEP: *value = state[microphone_in_sleep_offset]; break;
    case OBSBOT_MICROPHONE_AUTO_GAIN: *value = state[microphone_auto_gain_offset]; break;
    case OBSBOT_MICROPHONE_DISTANCE: *value = state[microphone_distance_offset] & 0x0f; break;
    case OBSBOT_NOISE_REDUCTION: *value = state[noise_reduction_offset]; break;
    case OBSBOT_STATUS_LIGHT: *value = state[status_light_offset]; break;
    case OBSBOT_GESTURE_FRAMING: *value = read_gestures(state).framing; break;
    case OBSBOT_GESTURE_FRAMING_STYLE: *value = read_gestures(state).style; break;
    case OBSBOT_GESTURE_ZOOM: *value = read_gestures(state).zoom; break;
    case OBSBOT_GESTURE_ZOOM_RATIO: *value = read_gestures(state).ratio; break;
    default: return -EOPNOTSUPP;
    }
    return 0;
}

int obsbot_write(int fd, uint32_t id, int32_t value) {
    const auto byte = static_cast<uint8_t>(value);
    switch (id) {
    case OBSBOT_AUTO_FRAMING: return write_setting(fd, 0x16, {byte, byte});
    case OBSBOT_FACE_EXPOSURE: return write_setting(fd, 0x03, {byte});
    case OBSBOT_HDR: return write_setting(fd, 0x01, {byte});
    case OBSBOT_AUTO_SLEEP: return write_setting(fd, 0x0b, {byte, static_cast<uint8_t>(value >> 8)});
    case OBSBOT_MICROPHONE_IN_SLEEP: return write_setting(fd, 0x13, {byte});
    case OBSBOT_MICROPHONE_AUTO_GAIN: return write_setting(fd, 0x17, {byte});
    case OBSBOT_MICROPHONE_DISTANCE: return write_setting(fd, 0x1b, {byte});
    case OBSBOT_STATUS_LIGHT: return write_setting(fd, 0x1a, {byte});
    case OBSBOT_GESTURE_FRAMING:
    case OBSBOT_GESTURE_FRAMING_STYLE:
    case OBSBOT_GESTURE_ZOOM:
    case OBSBOT_GESTURE_ZOOM_RATIO:
        return write_gesture(fd, id, value);
    default: return -EOPNOTSUPP;
    }
}
