const { eq } = require('../harness');

// struct tcphdr { ...; u_int8_t th_x2 : 4, th_off : 4; ... }
const header = new tcphdr();
header.th_off = 5;
header.th_x2 = 2;
eq([header.th_off, header.th_x2], [5, 2], "bitfield write/read");
const bytes = new Uint8Array(interop.bufferFromData(interop.handleof(header), 13));
eq(bytes[12], 0x52, "bitfields as C reads them");
bytes[12] = 0xa1;
eq([header.th_off, header.th_x2], [10, 1], "bitfields as C writes them");
