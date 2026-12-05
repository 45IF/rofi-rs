#define _POSIX_C_SOURCE 200809L
#include <inttypes.h>
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <time.h>
#include <unistd.h>

int main(int argc, char **argv) {
    struct timespec startup;
    if (clock_gettime(CLOCK_MONOTONIC, &startup) || argc != 2) return 2;
    int fd = open(argv[1], O_WRONLY | O_CREAT | O_EXCL, 0600);
    if (fd < 0) return 2;
    uint64_t timestamp = (uint64_t)startup.tv_sec * 1000000000 + startup.tv_nsec;
    int result = dprintf(fd, "%" PRIu64 "\n", timestamp);
    close(fd);
    return result < 0 ? 2 : 0;
}
