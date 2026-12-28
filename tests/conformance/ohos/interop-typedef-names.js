const { eq } = require('../harness');

// struct ImagePacker_Opts_ { ... }; typedef struct ImagePacker_Opts_ ImagePacker_Opts;
// the typedef is the struct's name, its tag the same constructor
eq(typeof ImagePacker_Opts, 'function', 'struct by typedef name');
eq(ImagePacker_Opts_ === ImagePacker_Opts, true, 'struct tag is the same constructor');
eq(interop.sizeof(new ImagePacker_Opts_()), interop.sizeof(ImagePacker_Opts), 'same layout');

// `struct sigaltstack` and the function sigaltstack
const current = new stack_t();
eq(sigaltstack(null, current), 0, 'typedef where C takes the tag');
eq(typeof current.ss_flags, 'number', 'filled by C');
