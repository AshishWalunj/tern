// Loaded into Tern by tests/links.mjs (DYLD_INSERT_LIBRARIES): stands for a network drive that is slow or no longer
// answers, without mounting one. A check of a path in a folder named slow-drive takes 3 seconds, in dead-drive a
// minute, and each is noted as a byte in the file SLOW_DISK_LOG names.
#include <fcntl.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static int slow_stat(const char *path, struct stat *out) {
    int seconds = strstr(path, "/slow-drive/") ? 3 : strstr(path, "/dead-drive/") ? 60 : 0;
    if (seconds) {
        const char *log = getenv("SLOW_DISK_LOG");
        int file = log ? open(log, O_WRONLY | O_CREAT | O_APPEND, 0600) : -1;
        if (file >= 0) {
            write(file, ".", 1);
            close(file);
        }
        sleep(seconds);
    }
    return stat(path, out);
}

__attribute__((used, section("__DATA,__interpose"))) static const struct {
    const void *with, *instead_of;
} swap[] = {{slow_stat, stat}};
