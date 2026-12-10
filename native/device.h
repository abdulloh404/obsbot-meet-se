#ifndef OBSBOT_DEVICE_H
#define OBSBOT_DEVICE_H

#ifdef __cplusplus
extern "C" {
#endif

int camera_device_open(const char *path);
int camera_device_ioctl(int fd, unsigned long request, void *argument);
void camera_device_close(int fd);

#ifdef __cplusplus
}
#endif

#endif
