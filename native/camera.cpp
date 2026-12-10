#include "camera.h"
#include "device.h"

#include <linux/videodev2.h>

#include <algorithm>
#include <cerrno>
#include <climits>
#include <cstring>
#include <memory>
#include <new>

struct Camera {
    explicit Camera(int fd) : fd(fd) {}

    ~Camera() {
        camera_device_close(fd);
    }

    const int fd;
    v4l2_capability capability{};
};

static void copy_text(char *destination, size_t size, const char *source, size_t source_size) {
    const size_t length = std::min(size - 1, strnlen(source, source_size));
    std::memcpy(destination, source, length);
    destination[length] = '\0';
}

int camera_open(const char *path, Camera **out) {
    if (!out) {
        return -EINVAL;
    }
    *out = nullptr;
    if (!path) {
        return -EINVAL;
    }

    const int fd = camera_device_open(path);
    if (fd < 0) {
        return fd;
    }

    auto camera = std::unique_ptr<Camera>(new (std::nothrow) Camera(fd));
    if (!camera) {
        camera_device_close(fd);
        return -ENOMEM;
    }

    const int result = camera_device_ioctl(fd, VIDIOC_QUERYCAP, &camera->capability);
    if (result < 0) {
        return result;
    }

    const auto &capability = camera->capability;
    const uint32_t node_caps = capability.capabilities & V4L2_CAP_DEVICE_CAPS
        ? capability.device_caps : capability.capabilities;
    if (!(node_caps & (V4L2_CAP_VIDEO_CAPTURE | V4L2_CAP_VIDEO_CAPTURE_MPLANE))) {
        return -ENODEV;
    }

    *out = camera.release();
    return 0;
}

void camera_close(Camera *camera) {
    delete camera;
}

int camera_name(Camera *camera, char *buffer, size_t size) {
    if (!camera || !buffer || size == 0) {
        return -EINVAL;
    }

    const auto &card = camera->capability.card;
    copy_text(buffer, size, reinterpret_cast<const char *>(card), sizeof(card));
    return 0;
}

int camera_control(Camera *camera, uint32_t id, CameraControl *out) {
    if (!camera || !out) {
        return -EINVAL;
    }

    v4l2_query_ext_ctrl query{};
    query.id = id;
    const int result = camera_device_ioctl(camera->fd, VIDIOC_QUERY_EXT_CTRL, &query);
    if (result < 0) {
        return result;
    }

    out->id = query.id;
    out->type = query.type;
    out->flags = query.flags;
    out->elem_size = query.elem_size;
    out->elems = query.elems;
    out->nr_of_dims = query.nr_of_dims;
    std::memcpy(out->dims, query.dims, sizeof(out->dims));
    out->min = query.minimum;
    out->max = query.maximum;
    out->default_value = query.default_value;
    out->step = query.step;
    if (query.type == V4L2_CTRL_TYPE_BITMASK) {
        out->max = static_cast<uint32_t>(query.maximum);
        out->default_value = static_cast<uint32_t>(query.default_value);
    }
    copy_text(out->name, sizeof(out->name), query.name, sizeof(query.name));
    return 0;
}

int camera_next_control(Camera *camera, uint32_t after, CameraControl *out) {
    if (!camera || !out) {
        return -EINVAL;
    }

    const uint32_t query_id = after | V4L2_CTRL_FLAG_NEXT_CTRL | V4L2_CTRL_FLAG_NEXT_COMPOUND;
    const int result = camera_control(camera, query_id, out);
    if (result == -EINVAL) {
        return 0;
    }
    if (result < 0) {
        return result;
    }
    if (out->id <= after) {
        return -EIO;
    }

    return 1;
}

int camera_menu_entry(Camera *camera, uint32_t id, uint32_t index, int64_t *integer_value, char *label, size_t size) {
    if (!camera || (integer_value ? label != nullptr : !label || size == 0)) {
        return -EINVAL;
    }

    v4l2_querymenu menu{};
    menu.id = id;
    menu.index = index;
    const int result = camera_device_ioctl(camera->fd, VIDIOC_QUERYMENU, &menu);
    if (result < 0) {
        return result;
    }

    if (integer_value) {
        *integer_value = menu.value;
    } else {
        copy_text(label, size, reinterpret_cast<const char *>(menu.name), sizeof(menu.name));
    }
    return 0;
}

static int control_value(Camera *camera, unsigned long request, v4l2_ext_control &control) {
    v4l2_ext_controls controls{};
    controls.which = V4L2_CTRL_WHICH_CUR_VAL;
    controls.count = 1;
    controls.controls = &control;
    return camera_device_ioctl(camera->fd, request, &controls);
}

int camera_get_scalar(Camera *camera, uint32_t id, uint32_t type, int64_t *out) {
    if (!camera || !out) {
        return -EINVAL;
    }

    v4l2_ext_control control{};
    control.id = id;
    const int result = control_value(camera, VIDIOC_G_EXT_CTRLS, control);
    if (result < 0) {
        return result;
    }

    switch (type) {
    case V4L2_CTRL_TYPE_INTEGER64:
        *out = control.value64;
        break;
    case V4L2_CTRL_TYPE_BITMASK:
        *out = static_cast<uint32_t>(control.value);
        break;
    default:
        *out = control.value;
        break;
    }

    return 0;
}

int camera_set_scalar(Camera *camera, uint32_t id, uint32_t type, int64_t value) {
    if (!camera) {
        return -EINVAL;
    }

    v4l2_ext_control control{};
    control.id = id;
    switch (type) {
    case V4L2_CTRL_TYPE_INTEGER64:
        control.value64 = value;
        break;
    case V4L2_CTRL_TYPE_BITMASK:
        if (value < 0 || value > UINT32_MAX) {
            return -ERANGE;
        }
        control.value = static_cast<int32_t>(static_cast<uint32_t>(value));
        break;
    default:
        if (value < INT32_MIN || value > INT32_MAX) {
            return -ERANGE;
        }
        control.value = static_cast<int32_t>(value);
        break;
    }

    return control_value(camera, VIDIOC_S_EXT_CTRLS, control);
}

int camera_get_payload(Camera *camera, uint32_t id, void *buffer, uint32_t size) {
    if (!camera || (!buffer && size != 0) || size > INT_MAX) {
        return -EINVAL;
    }

    v4l2_ext_control control{};
    control.id = id;
    control.size = size;
    control.ptr = buffer;
    const int result = control_value(camera, VIDIOC_G_EXT_CTRLS, control);
    if (result < 0) {
        return result;
    }
    if (control.size > size) {
        return -EOVERFLOW;
    }
    return static_cast<int>(control.size);
}

int camera_set_payload(Camera *camera, uint32_t id, const void *buffer, uint32_t size) {
    if (!camera || (!buffer && size != 0)) {
        return -EINVAL;
    }

    std::unique_ptr<unsigned char[]> payload;
    if (size != 0) {
        payload.reset(new (std::nothrow) unsigned char[size]);
        if (!payload) {
            return -ENOMEM;
        }
        std::memcpy(payload.get(), buffer, size);
    }

    v4l2_ext_control control{};
    control.id = id;
    control.size = size;
    control.ptr = payload.get();
    return control_value(camera, VIDIOC_S_EXT_CTRLS, control);
}
