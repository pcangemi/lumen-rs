// The functions of mac/engine/src/lib.rs.
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

char *lumen_open(const char *resources, const char *data, const char *language);
char *lumen_said(const char *name, size_t levels);
char *lumen_call(const char *command, const char *value);
uint8_t *lumen_preview(size_t *length);
void lumen_free(char *text);
void lumen_free_bytes(uint8_t *bytes, size_t length);

typedef struct {
    uint64_t number;
    uint32_t width, height;
    uint8_t *pixels;
    float x, z, heading;
    uint32_t level;
    int32_t room;
    bool flying;
    uint32_t samples;
} LumenFrame;
int32_t lumen_frame(uint64_t after, uint32_t wait, LumenFrame *frame);
