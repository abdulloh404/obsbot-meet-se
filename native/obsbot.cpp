#include "obsbot.h"
#include "device.h"

#include <linux/usb/video.h>
#include <linux/uvcvideo.h>

#include <algorithm>
#include <array>
#include <cerrno>
#include <chrono>
#include <initializer_list>
#include <thread>

namespace {
constexpr uint8_t extension_unit = 2;
constexpr uint8_t settings_selector = 6;
constexpr uint8_t mailbox_selector = 2;
constexpr size_t report_size = 60;
constexpr size_t mailbox_header_size = 12;
constexpr size_t mailbox_payload_offset = 16;
using Report = std::array<uint8_t, report_size>;

constexpr size_t hdr_offset = 0x06;
constexpr size_t face_exposure_offset = 0x07;
constexpr size_t noise_reduction_offset = 0x08;
constexpr size_t sleep_offset = 0x09;
constexpr size_t auto_sleep_offset = 0x0a;
constexpr size_t face_focus_offset = 0x0d;
constexpr size_t microphone_in_sleep_offset = 0x10;
constexpr size_t field_of_view_offset = 0x11;
constexpr size_t mirror_offset = 0x13;
constexpr size_t auto_framing_offset = 0x18;
constexpr size_t microphone_auto_gain_offset = 0x19;
constexpr size_t auto_framing_submode_offset = 0x1c;
constexpr size_t status_light_offset = 0x21;
constexpr size_t microphone_distance_offset = 0x22;
constexpr size_t gesture_offset = 0x26;

struct GestureSettings {
    uint8_t framing;
    uint8_t style;
    uint8_t zoom;
    uint16_t ratio;
};

int query(int fd, uint8_t selector, uint8_t request, uint8_t *data, uint16_t size) {
    uvc_xu_control_query control{};
    control.unit = extension_unit;
    control.selector = selector;
    control.query = request;
    control.size = size;
    control.data = data;
    return camera_device_ioctl(fd, UVCIOC_CTRL_QUERY, &control);
}

uint16_t read_le16(const uint8_t *data) {
    return static_cast<uint16_t>(data[0] | (data[1] << 8));
}

int read_state(int fd, Report &state) {
    return query(fd, settings_selector, UVC_GET_CUR, state.data(), state.size());
}

int write_setting(int fd, uint8_t command, std::initializer_list<uint8_t> payload) {
    Report report{};
    report[0] = command;
    report[1] = static_cast<uint8_t>(payload.size());
    std::copy(payload.begin(), payload.end(), report.begin() + 2);
    return query(fd, settings_selector, UVC_SET_CUR, report.data(), report.size());
}

void write_le16(uint8_t *data, uint16_t value) {
    data[0] = static_cast<uint8_t>(value);
    data[1] = static_cast<uint8_t>(value >> 8);
}

uint16_t crc16_usb(const uint8_t *data, size_t size) {
    uint16_t crc = 0xffff;
    for (size_t index = 0; index < size; ++index) {
        crc ^= data[index];
        for (int bit = 0; bit < 8; ++bit) {
            crc = (crc >> 1) ^ ((crc & 1) != 0 ? 0xa001 : 0);
        }
    }
    return crc ^ 0xffff;
}

Report mailbox_request(uint8_t flags, uint8_t sequence, uint8_t destination, uint16_t command,
                       std::initializer_list<uint8_t> payload) {
    Report request{};
    request[0] = 0xaa;
    request[1] = flags;
    request[2] = sequence;
    request[4] = mailbox_header_size;
    request[8] = 0x0a;
    request[9] = destination;
    write_le16(request.data() + 10, command);
    write_le16(request.data() + 6, crc16_usb(request.data(), mailbox_header_size));
    write_le16(request.data() + 12, static_cast<uint16_t>(payload.size()));
    std::copy(payload.begin(), payload.end(), request.begin() + mailbox_payload_offset);
    if ((flags & 0x60) != 0) {
        write_le16(request.data() + 14, crc16_usb(request.data() + 12, 4 + payload.size()));
    }
    return request;
}

using Deadline = std::chrono::steady_clock::time_point;

int mailbox_exchange(int fd, Report request, Report &reply, Deadline deadline) {
    using namespace std::chrono_literals;

    auto result = query(fd, mailbox_selector, UVC_SET_CUR, request.data(), request.size());
    if (result < 0) {
        return result;
    }

    while (std::chrono::steady_clock::now() < deadline) {
        std::this_thread::sleep_for(20ms);
        result = query(fd, mailbox_selector, UVC_GET_CUR, reply.data(), reply.size());
        if (result == -EAGAIN || result == -EPIPE || result == -ETIMEDOUT) {
            continue;
        }
        if (result < 0) {
            return result;
        }
        if (reply[0] != request[0] || read_le16(reply.data() + 2) != read_le16(request.data() + 2)
            || reply[8] != request[9] || reply[9] != request[8]
            || read_le16(reply.data() + 10) != read_le16(request.data() + 10)) {
            continue;
        }

        const auto header_size = read_le16(reply.data() + 4);
        if (header_size != mailbox_header_size && header_size != mailbox_payload_offset) {
            continue;
        }
        const auto checksum = read_le16(reply.data() + 6);
        write_le16(reply.data() + 6, 0);
        if (crc16_usb(reply.data(), header_size) != checksum) {
            continue;
        }
        if ((reply[1] & 0x80) != 0) {
            return -EIO;
        }
        const auto size = read_le16(reply.data() + 12);
        if (header_size != mailbox_header_size || (reply[1] & 0x60) == 0
            || size > reply.size() - mailbox_payload_offset) {
            return -EPROTO;
        }
        return size;
    }
    return -ETIMEDOUT;
}

int write_mailbox_setting(int fd, uint16_t command, uint8_t enabled) {
    using namespace std::chrono_literals;

    const auto deadline = std::chrono::steady_clock::now() + 3s;
    Report reply{};
    auto result = mailbox_exchange(fd, mailbox_request(0x01, 0, 0x0d, 0x1808, {0x08}), reply, deadline);
    if (result < 6) {
        return result < 0 ? result : -EPROTO;
    }

    // คำสั่ง mailbox ต้องใช้ address ที่อ่านจากกล้องตัวเดียวกันในรอบนี้
    std::array<uint8_t, 8> address{};
    std::copy_n(reply.begin() + mailbox_payload_offset + result - 6, 6, address.begin());
    address[6] = 1;
    address[7] = 1;

    auto version = mailbox_request(0x01, 1, 0x0d, 0x0408, {0x01});
    std::copy_n(address.begin(), 6, version.begin() + 18);
    result = mailbox_exchange(fd, version, reply, deadline);
    if (result < 0) {
        return result;
    }
    result = mailbox_exchange(fd, mailbox_request(0x01, 2, 0x0d, 0x1948, {0x08}), reply, deadline);
    if (result < 0) {
        return result;
    }
    auto serial = mailbox_request(0x01, 3, 0x0d, 0x18c8, {0x01});
    std::copy(address.begin(), address.end(), serial.begin() + 26);
    result = mailbox_exchange(fd, serial, reply, deadline);
    if (result < 0) {
        return result;
    }

    auto request = mailbox_request(0x25, 4, 0x02, command, {enabled, 0, 0, 0});
    std::copy(address.begin(), address.end(), request.begin() + 26);
    return query(fd, mailbox_selector, UVC_SET_CUR, request.data(), request.size());
}

int read_framing(const Report &state) {
    switch (state[auto_framing_offset]) {
    case 0: return 0;
    case 1: return 1;
    case 2:
        if (state[auto_framing_submode_offset] == 1) return 2;
        if (state[auto_framing_submode_offset] == 2) return 3;
        return -1;
    }
    return -EOPNOTSUPP;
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
    const int result = query(fd, settings_selector, UVC_GET_LEN, length, sizeof(length));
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
    case OBSBOT_AUTO_FRAMING: {
        const int mode = read_framing(state);
        if (mode == -EOPNOTSUPP) {
            return mode;
        }
        *value = mode;
        break;
    }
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
    case OBSBOT_FIELD_OF_VIEW: *value = state[field_of_view_offset]; break;
    default: return -EOPNOTSUPP;
    }
    return 0;
}

int obsbot_write(int fd, uint32_t id, int32_t value) {
    const auto byte = static_cast<uint8_t>(value);
    switch (id) {
    case OBSBOT_AUTO_FRAMING:
        if (value < 2) {
            return write_setting(fd, 0x16, {byte, byte});
        }
        return write_setting(fd, 0x16, {2, static_cast<uint8_t>(value - 1)});
    case OBSBOT_FACE_EXPOSURE: return write_setting(fd, 0x03, {byte});
    case OBSBOT_FACE_FOCUS: return write_mailbox_setting(fd, 0x3602, byte);
    case OBSBOT_HDR: return write_setting(fd, 0x01, {byte});
    case OBSBOT_FIELD_OF_VIEW: return write_setting(fd, 0x04, {byte});
    case OBSBOT_MIRROR: return write_setting(fd, 0x14, {byte});
    case OBSBOT_SLEEP: return write_mailbox_setting(fd, 0xa0c2, byte);
    case OBSBOT_AUTO_SLEEP: return write_setting(fd, 0x0b, {byte, static_cast<uint8_t>(value >> 8)});
    case OBSBOT_MICROPHONE_IN_SLEEP: return write_setting(fd, 0x13, {byte});
    case OBSBOT_MICROPHONE_AUTO_GAIN: return write_setting(fd, 0x17, {byte});
    case OBSBOT_MICROPHONE_DISTANCE: return write_setting(fd, 0x1b, {byte});
    case OBSBOT_NOISE_REDUCTION: return write_setting(fd, 0x0a, {byte});
    case OBSBOT_STATUS_LIGHT: return write_setting(fd, 0x1a, {byte});
    case OBSBOT_GESTURE_FRAMING:
    case OBSBOT_GESTURE_FRAMING_STYLE:
    case OBSBOT_GESTURE_ZOOM:
    case OBSBOT_GESTURE_ZOOM_RATIO:
        return write_gesture(fd, id, value);
    default: return -EOPNOTSUPP;
    }
}
