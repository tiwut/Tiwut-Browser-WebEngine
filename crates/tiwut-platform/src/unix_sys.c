#define _GNU_SOURCE
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/resource.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <unistd.h>

int tiwut_shm_create(const char *name, size_t size, int *out_fd, void **out_ptr) {
    if (!name || size == 0 || !out_fd || !out_ptr) {
        errno = EINVAL;
        return -1;
    }
    int fd = shm_open(name, O_CREAT | O_RDWR | O_EXCL, 0600);
    if (fd < 0) {
        return -1;
    }
    /* Immediately unlink so no stale SHM path stays in global namespace if process crashes. */
    shm_unlink(name);
    if (ftruncate(fd, (off_t)size) != 0) {
        int saved = errno;
        close(fd);
        errno = saved;
        return -1;
    }
    void *ptr = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (ptr == MAP_FAILED) {
        int saved = errno;
        close(fd);
        errno = saved;
        return -1;
    }
    *out_fd = fd;
    *out_ptr = ptr;
    return 0;
}

int tiwut_shm_map_fd(int fd, size_t size, void **out_ptr) {
    if (fd < 0 || size == 0 || !out_ptr) {
        errno = EINVAL;
        return -1;
    }
    void *ptr = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (ptr == MAP_FAILED) {
        return -1;
    }
    *out_ptr = ptr;
    return 0;
}

size_t tiwut_shm_fd_size(int fd) {
    if (fd < 0) return 0;
    struct stat st;
    if (fstat(fd, &st) != 0 || st.st_size <= 0) {
        return 0;
    }
    return (size_t)st.st_size;
}

void tiwut_shm_unmap(void *ptr, size_t size) {
    if (ptr && ptr != MAP_FAILED && size > 0) {
        munmap(ptr, size);
    }
}

void tiwut_close_fd(int fd) {
    if (fd >= 0) {
        close(fd);
    }
}

int tiwut_socketpair(int fds[2]) {
    if (!fds) {
        errno = EINVAL;
        return -1;
    }
    if (socketpair(AF_UNIX, SOCK_STREAM, 0, fds) != 0) {
        return -1;
    }
    int flags0 = fcntl(fds[0], F_GETFD, 0);
    if (flags0 >= 0) fcntl(fds[0], F_SETFD, flags0 | FD_CLOEXEC);
    int flags1 = fcntl(fds[1], F_GETFD, 0);
    if (flags1 >= 0) fcntl(fds[1], F_SETFD, flags1 | FD_CLOEXEC);

    /* Increase Unix socket buffers to comfortably move frame notifications & resources. */
    int buf_size = 512 * 1024;
    setsockopt(fds[0], SOL_SOCKET, SO_SNDBUF, &buf_size, sizeof(buf_size));
    setsockopt(fds[0], SOL_SOCKET, SO_RCVBUF, &buf_size, sizeof(buf_size));
    setsockopt(fds[1], SOL_SOCKET, SO_SNDBUF, &buf_size, sizeof(buf_size));
    setsockopt(fds[1], SOL_SOCKET, SO_RCVBUF, &buf_size, sizeof(buf_size));
    return 0;
}

int tiwut_prepare_child_fd(int src_fd, int target_fd) {
    if (src_fd != target_fd) {
        if (dup2(src_fd, target_fd) < 0) {
            return -1;
        }
        close(src_fd);
    }
    int flags = fcntl(target_fd, F_GETFD, 0);
    if (flags >= 0) {
        if (fcntl(target_fd, F_SETFD, flags & ~FD_CLOEXEC) < 0) {
            return -1;
        }
    }
    return 0;
}

int tiwut_set_nonblocking(int fd, int nonblocking) {
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags < 0) return -1;
    if (nonblocking) {
        flags |= O_NONBLOCK;
    } else {
        flags &= ~O_NONBLOCK;
    }
    return fcntl(fd, F_SETFL, flags);
}

int tiwut_send_bytes_with_fd(int sock_fd, const uint8_t *buf, size_t len, int attach_fd) {
    struct msghdr msg;
    memset(&msg, 0, sizeof(msg));

    struct iovec iov;
    iov.iov_base = (void *)buf;
    iov.iov_len = len;
    msg.msg_iov = &iov;
    msg.msg_iovlen = 1;

    char cbuf[CMSG_SPACE(sizeof(int))];
    memset(cbuf, 0, sizeof(cbuf));
    if (attach_fd >= 0) {
        msg.msg_control = cbuf;
        msg.msg_controllen = sizeof(cbuf);
        struct cmsghdr *cmsg = CMSG_FIRSTHDR(&msg);
        cmsg->cmsg_level = SOL_SOCKET;
        cmsg->cmsg_type = SCM_RIGHTS;
        cmsg->cmsg_len = CMSG_LEN(sizeof(int));
        memcpy(CMSG_DATA(cmsg), &attach_fd, sizeof(int));
    }

    ssize_t sent = sendmsg(sock_fd, &msg, 0);
    if (sent < 0) {
        return (errno == EAGAIN || errno == EWOULDBLOCK) ? -2 : -1;
    }
    return (int)sent;
}

ssize_t tiwut_recv_bytes_with_fd(int sock_fd, uint8_t *buf, size_t cap, int *out_fd) {
    if (out_fd) *out_fd = -1;
    struct msghdr msg;
    memset(&msg, 0, sizeof(msg));

    struct iovec iov;
    iov.iov_base = buf;
    iov.iov_len = cap;
    msg.msg_iov = &iov;
    msg.msg_iovlen = 1;

    char cbuf[CMSG_SPACE(sizeof(int) * 4)];
    memset(cbuf, 0, sizeof(cbuf));
    msg.msg_control = cbuf;
    msg.msg_controllen = sizeof(cbuf);

    ssize_t n = recvmsg(sock_fd, &msg, 0);
    if (n < 0) {
        if (errno == EAGAIN || errno == EWOULDBLOCK) return -2;
        return -1;
    }
    if (out_fd && msg.msg_controllen > 0) {
        for (struct cmsghdr *cmsg = CMSG_FIRSTHDR(&msg); cmsg != NULL; cmsg = CMSG_NXTHDR(&msg, cmsg)) {
            if (cmsg->cmsg_level == SOL_SOCKET && cmsg->cmsg_type == SCM_RIGHTS) {
                int rfd = -1;
                memcpy(&rfd, CMSG_DATA(cmsg), sizeof(int));
                *out_fd = rfd;
                break;
            }
        }
    }
    return n;
}

int tiwut_poll_fds(const int *fds, size_t count, int timeout_ms, uint8_t *ready_mask) {
    if (count == 0) {
        struct pollfd dummy = { .fd = -1, .events = 0, .revents = 0 };
        return poll(&dummy, 0, timeout_ms);
    }
    if (count > 256) return -1;
    struct pollfd pfds[256];
    for (size_t i = 0; i < count; i++) {
        pfds[i].fd = fds[i];
        pfds[i].events = POLLIN;
        pfds[i].revents = 0;
        ready_mask[i] = 0;
    }
    int rc = poll(pfds, (nfds_t)count, timeout_ms);
    if (rc > 0) {
        for (size_t i = 0; i < count; i++) {
            if (pfds[i].revents & (POLLIN | POLLHUP | POLLERR)) {
                ready_mask[i] = 1;
            }
        }
    }
    return rc;
}

int tiwut_apply_rlimits(uint64_t max_nofile) {
    struct rlimit core_lim = { 0, 0 };
    setrlimit(RLIMIT_CORE, &core_lim);

    if (max_nofile > 0) {
        struct rlimit cur;
        if (getrlimit(RLIMIT_NOFILE, &cur) == 0) {
            rlim_t target = (rlim_t)max_nofile;
            if (target < cur.rlim_cur) {
                struct rlimit next = { target, target };
                setrlimit(RLIMIT_NOFILE, &next);
            }
        }
    }
    return 0;
}

int tiwut_getpid(void) {
    return (int)getpid();
}

int tiwut_create_pipe(int fds[2]) {
    if (pipe(fds) != 0) return -1;
    tiwut_set_nonblocking(fds[0], 1);
    tiwut_set_nonblocking(fds[1], 1);
    return 0;
}

void tiwut_write_byte(int fd, uint8_t b) {
    ssize_t unused = write(fd, &b, 1);
    (void)unused;
}

void tiwut_drain_pipe(int fd) {
    uint8_t buf[64];
    while (read(fd, buf, sizeof(buf)) > 0) {}
}
