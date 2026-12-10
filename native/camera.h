#ifndef OBSBOT_CAMERA_H
#define OBSBOT_CAMERA_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct Camera Camera;

typedef struct CameraControl {
    uint32_t id;
    uint32_t type;
    uint32_t flags;
    uint32_t elem_size;
    uint32_t elems;
    uint32_t nr_of_dims;
    uint32_t dims[4];
    int64_t min;
    int64_t max;
    int64_t default_value;
    uint64_t step;
    char name[32];
} CameraControl;

int camera_open(const char *path, Camera **out);
void camera_close(Camera *camera);
int camera_name(Camera *camera, char *buffer, size_t size);

int camera_control(Camera *camera, uint32_t id, CameraControl *out);
int camera_next_control(Camera *camera, uint32_t after, CameraControl *out);
int camera_menu_entry(Camera *camera, uint32_t id, uint32_t index, int64_t *integer_value, char *label, size_t size);

int camera_get_scalar(Camera *camera, uint32_t id, uint32_t type, int64_t *out);
int camera_set_scalar(Camera *camera, uint32_t id, uint32_t type, int64_t value);
int camera_get_payload(Camera *camera, uint32_t id, void *buffer, uint32_t size);
int camera_set_payload(Camera *camera, uint32_t id, const void *buffer, uint32_t size);

#ifdef __cplusplus
}
#endif

#endif
