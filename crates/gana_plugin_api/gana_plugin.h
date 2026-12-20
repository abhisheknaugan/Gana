#ifndef GANA_PLUGIN_H
#define GANA_PLUGIN_H
#include <stddef.h>
#include <stdint.h>

#define GANA_PLUGIN_ABI_VERSION 1

typedef struct {
    uint32_t abi_version;
    size_t struct_size;
    void *user;
    int32_t (*log)(void *, const uint8_t *, size_t);
    int32_t (*register_command)(void *, uint32_t, const uint8_t *, size_t);
} GanaHostApi;

typedef struct {
    uint32_t abi_version;
    size_t struct_size;
    uint8_t name[64];
    int32_t (*init)(const GanaHostApi *, void **);
    int32_t (*invoke)(void *, uint32_t, const uint8_t *, size_t);
    void (*shutdown)(void *);
} GanaPluginDescriptor;

/* Export this symbol from the shared library. */
const GanaPluginDescriptor *gana_plugin_entry(void);
#endif
