/*
 * libnativescript_icu.so for @nativescript/linux-icu: ICU's common data in a data-only
 * shared library (no code, no libc), read by nativescript_core::icu. Built by
 * scripts/build-icu.sh with ICUDTL (path to icudtl.dat, quoted) and ICU_MAJOR.
 *
 * Exports:
 *   nativescript_icu_data     the data, 16-byte aligned as V8 requires
 *   nativescript_icu_size     its length in bytes (u64)
 *   nativescript_icu_version  its ICU major version (u32)
 */
#if !defined(ICUDTL) || !defined(ICU_MAJOR)
#error "build with -DICUDTL='\"path/to/icudtl.dat\"' -DICU_MAJOR=<n> (see scripts/build-icu.sh)"
#endif

    .section .rodata.nativescript_icu, "a", %progbits

    .balign 16
    .globl nativescript_icu_data
    .type nativescript_icu_data, %object
nativescript_icu_data:
    .incbin ICUDTL
nativescript_icu_data_end:
    .size nativescript_icu_data, nativescript_icu_data_end - nativescript_icu_data

    .balign 8
    .globl nativescript_icu_size
    .type nativescript_icu_size, %object
nativescript_icu_size:
    .quad nativescript_icu_data_end - nativescript_icu_data
    .size nativescript_icu_size, 8

    .globl nativescript_icu_version
    .type nativescript_icu_version, %object
nativescript_icu_version:
    .long ICU_MAJOR
    .size nativescript_icu_version, 4

    .section .note.GNU-stack, "", %progbits
