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
#ifdef __cplusplus
}
#endif
#endif
