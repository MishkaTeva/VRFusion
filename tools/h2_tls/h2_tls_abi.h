#ifndef VRFUSION_H2_TLS_ABI_H
#define VRFUSION_H2_TLS_ABI_H
#include <stddef.h>
#include <stdint.h>
#ifdef __cplusplus
extern "C" {
#endif
typedef struct H2TlsIdentity H2TlsIdentity;
typedef struct H2TlsNativeClient H2TlsNativeClient;
typedef struct H2TlsCallbacks {
    void* context;
    ptrdiff_t (*read)(void*,uint8_t*,size_t); // <= offered length; 0 EOF, -1 failure
    ptrdiff_t (*write)(void*,const uint8_t*,size_t); // positive <= length, -1 failure
    int32_t (*flush)(void*); // 1 success
    int32_t (*current)(void*); // 1 only for exact, still-current selected lifetime
    void (*close)(void*); // retire the exact transferred stream once
} H2TlsCallbacks;

/* No functions perform network route selection, file or trust-store I/O.
 * Caller must serialize these operations, keep callback/context alive,
 * ensure bounded I/O and close on owner revocation. No callback may re-enter
 * the same handle or throw across the ABI. Public DER and pin only. */
H2TlsIdentity* h2_tls_identity_new(void);
void h2_tls_identity_free(H2TlsIdentity*);
ptrdiff_t h2_tls_identity_public_der(const H2TlsIdentity*,uint8_t* out,size_t capacity); /* null/0 queries size */
int32_t h2_tls_identity_pin(const H2TlsIdentity*,uint8_t* out,size_t capacity);
/* Consumes non-null identity even on failure. A complete valid callback
 * table transfers ownership of its stream even on failure; an invalid table
 * does not transfer it. No retry; use new identity and selected attempt. */
H2TlsNativeClient* h2_tls_client_open(H2TlsIdentity*,const uint8_t* peer_der,size_t der_len,const uint8_t* peer_pin,size_t pin_len,H2TlsCallbacks);
int32_t h2_tls_client_current(H2TlsNativeClient*);
ptrdiff_t h2_tls_client_read(H2TlsNativeClient*,uint8_t* out,size_t len);
ptrdiff_t h2_tls_client_write(H2TlsNativeClient*,const uint8_t* data,size_t len);
int32_t h2_tls_client_flush(H2TlsNativeClient*);
void h2_tls_client_free(H2TlsNativeClient*);

#ifdef _WIN32
/* Selected-device route. Caller supplies trusted ADB.exe path and an
 * independently current exact selection generation; callback must also
 * verify the exact producer scope when non-null. No actual ADB invocation
 * until prepare(open public exchange), then open(after separate local video
 * gesture). All calls are serialized on the same thread. Complete valid
 * callback ownership transfers at begin even if validation fails. */
typedef struct H2SelectedHandle H2SelectedHandle;
typedef struct H2SelectedRoute {
    const uint8_t* serial; size_t serial_len;
    const uint8_t* usb; size_t usb_len;
    uint64_t transport_id, selection_epoch;
} H2SelectedRoute;
typedef struct H2SelectedScope {
    int64_t attempt,revision;uint64_t generation;int64_t epoch;
    uint32_t codec,width,height,fps_milli;
} H2SelectedScope;
typedef struct H2SelectedCallbacks {
    void* context;
    int32_t (*current)(void*,uint64_t selection_epoch,uint64_t transport_id,const H2SelectedScope* scope);
    void (*close)(void*);
} H2SelectedCallbacks;
H2SelectedHandle* h2_selected_begin(const uint16_t* adb_path,size_t path_len,H2SelectedRoute,H2SelectedCallbacks);
void h2_selected_free(H2SelectedHandle*);
int32_t h2_selected_pin(const H2SelectedHandle*,uint8_t* public_pin,size_t len); /* exact 32 */
int32_t h2_selected_prepare(H2SelectedHandle*,uint32_t timeout_ms);
int32_t h2_selected_open(H2SelectedHandle*,H2SelectedScope,uint32_t timeout_ms);
int32_t h2_selected_challenge(const H2SelectedHandle*,uint8_t* public_challenge,size_t len); /* exact 16 */
int32_t h2_selected_current(H2SelectedHandle*);
int32_t h2_selected_window(H2SelectedHandle*,uint32_t timeout_ms);
ptrdiff_t h2_selected_write(H2SelectedHandle*,const uint8_t*,size_t);
ptrdiff_t h2_selected_poll(H2SelectedHandle*,uint8_t*,size_t); /* 0 no data, -1 retired/error */
int32_t h2_selected_flush(H2SelectedHandle*);
void h2_selected_retire(H2SelectedHandle*);
#endif
#ifdef __cplusplus
}
#endif
#endif
