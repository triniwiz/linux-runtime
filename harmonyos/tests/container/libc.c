#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

static void check(size_t need, size_t size) {
  if (need > size) {
    fputs("buffer overflow detected\n", stderr);
    abort();
  }
}

size_t __strlen_chk(const char *s, size_t size) {
  size_t n = strlen(s);
  check(n + 1, size);
  return n;
}
char *__strchr_chk(const char *s, int c, size_t size) {
  __strlen_chk(s, size);
  return strchr(s, c);
}
char *__strrchr_chk(const char *s, int c, size_t size) {
  __strlen_chk(s, size);
  return strrchr(s, c);
}
void *__memchr_chk(const void *s, int c, size_t n, size_t size) {
  check(n, size);
  return memchr(s, c, n);
}
ssize_t __readlink_chk(const char *path, char *buffer, size_t n, size_t size) {
  check(n, size);
  return readlink(path, buffer, n);
}
int __vsnprintf_chk(char *buffer, size_t n, int flags, size_t size, const char *format, va_list args) {
  check(n, size);
  return vsnprintf(buffer, n, format, args);
}

struct mallinfo {
  int fields[10];
};
struct mallinfo mallinfo(void) { return (struct mallinfo){0}; }

int pthread_cond_clockwait(pthread_cond_t *cond, pthread_mutex_t *mutex, clockid_t clock, const struct timespec *until) {
  struct timespec from, at;
  clock_gettime(clock, &from);
  clock_gettime(CLOCK_REALTIME, &at);
  long long ns = at.tv_nsec + (until->tv_sec - from.tv_sec) * 1000000000LL + until->tv_nsec - from.tv_nsec;
  if (ns < 0) ns = 0;
  at.tv_sec += ns / 1000000000;
  at.tv_nsec = ns % 1000000000;
  return pthread_cond_timedwait(cond, mutex, &at);
}
