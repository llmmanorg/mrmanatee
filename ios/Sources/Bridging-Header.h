#include <stdint.h>

// The Rust library (crates/mrmanatee-mobile/src/ffi.rs).
typedef struct {
    int32_t (*launch)(const char *action_json);
    int32_t (*request_microphone)(void);
} HostCallbacks;

char *mrmanatee_start(const char *files_dir, HostCallbacks callbacks);
void mrmanatee_stop(void);
void mrmanatee_free_string(char *s);
