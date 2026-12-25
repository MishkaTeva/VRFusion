#ifndef VRFUSION_DOVI_LIVE_H
#define VRFUSION_DOVI_LIVE_H
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
/* Offline-tested, noncertified experimental P8.1 metadata serializer only. */
#define VRFUSION_DOVI_ABI_VERSION 1u
#define VRFUSION_DOVI_MAX_NAL_BYTES 512u
#define VRFUSION_DOVI_SCENE_REFRESH 1u
typedef struct VrfusionDoviStats {
    uint16_t measured_min, measured_max, measured_avg;
    uint16_t encoded_min, encoded_max, encoded_avg;
    uint16_t normalized, reserved;
} VrfusionDoviStats;
uint32_t vrfusion_dovi_abi_version(void);
/* Actual linear BT.2020 luminance proxy in nits, finite 0<=min<=mean<=max<=203.
 * Output includes four-byte Annex-B prefix + NAL62. No input frame memory or I/O.
 * Required output capacity >=512, all pointers writable, aligned and disjoint.
 * 0 success; -1 invalid input, -2 invalid buffers, -3 serialization error,
 * -4 internal panic. On failure written=0 (unless invalid written pointer),
 * no output data copied; stats only valid on success. */
int32_t vrfusion_dovi_make_rpu(uint32_t flags, float min_nits, float max_nits,
    float mean_nits, uint8_t* out, uint32_t capacity, uint32_t* written,
    VrfusionDoviStats* stats);
#ifdef __cplusplus
}
static_assert(sizeof(VrfusionDoviStats)==16,"DOVI stats ABI size mismatch");
#endif
#endif
