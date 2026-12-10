#ifndef OBSBOT_EXTENSIONS_H
#define OBSBOT_EXTENSIONS_H

#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

enum ObsbotControlId {
    OBSBOT_AUTO_FRAMING = 1,
    OBSBOT_FACE_EXPOSURE,
    OBSBOT_FACE_FOCUS,
    OBSBOT_HDR,
    OBSBOT_MIRROR,
    OBSBOT_SLEEP,
    OBSBOT_AUTO_SLEEP,
    OBSBOT_MICROPHONE_IN_SLEEP,
    OBSBOT_MICROPHONE_AUTO_GAIN,
    OBSBOT_MICROPHONE_DISTANCE,
    OBSBOT_NOISE_REDUCTION,
    OBSBOT_STATUS_LIGHT,
    OBSBOT_GESTURE_FRAMING,
    OBSBOT_GESTURE_FRAMING_STYLE,
    OBSBOT_GESTURE_ZOOM,
    OBSBOT_GESTURE_ZOOM_RATIO,
    OBSBOT_FIELD_OF_VIEW,
};

int obsbot_probe(int fd);
int obsbot_read(int fd, uint32_t id, int32_t *value);
int obsbot_write(int fd, uint32_t id, int32_t value);

#ifdef __cplusplus
}
#endif

#endif
