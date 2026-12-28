// Preloaded to act like a device that refuses executable memory.
#define _GNU_SOURCE
#include <errno.h>
#include <sys/mman.h>
#include <sys/syscall.h>
#include <unistd.h>

void *mmap(void *at, size_t size, int prot, int flags, int fd, off_t offset) {
  if ((prot & PROT_EXEC) && (flags & MAP_ANONYMOUS)) {
    errno = EACCES;
    return MAP_FAILED;
  }
  return (void *)syscall(SYS_mmap, at, size, prot, flags, fd, offset);
}

int mprotect(void *at, size_t size, int prot) {
  if (prot & PROT_EXEC) {
    errno = EACCES;
    return -1;
  }
  return syscall(SYS_mprotect, at, size, prot);
}
