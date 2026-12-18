#ifndef NS_OPENSSL_SHA_H
#define NS_OPENSSL_SHA_H

#include <stddef.h>

#define SHA256_DIGEST_LENGTH 32

unsigned char *SHA256(const unsigned char *d, size_t n, unsigned char *md);

#endif
