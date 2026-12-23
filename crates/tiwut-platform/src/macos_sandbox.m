#import <Foundation/Foundation.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* Declared in <sandbox.h> (deprecated annotation suppressed cleanly for SBPL usage). */
extern int sandbox_init(const char *profile, uint64_t flags, char **errorbuf);
extern void sandbox_free_error(char *errorbuf);

static const char *TIWUT_RENDERER_SBPL =
    "(version 1)\n"
    "(deny default)\n"
    "(allow process-info-pidinfo)\n"
    "(allow process-info-setcontrol (target self))\n"
    "(allow sysctl-read)\n"
    "(allow mach-lookup\n"
    "  (global-name \"com.apple.FontServer\")\n"
    "  (global-name \"com.apple.fonts\")\n"
    "  (global-name \"com.apple.FontObjectsServer\")\n"
    "  (global-name \"com.apple.CoreServices.coreservicesd\")\n"
    "  (global-name \"com.apple.system.logger\"))\n"
    "(allow ipc-posix-shm*)\n"
    "(allow file-read*\n"
    "  (subpath \"/System/Library/Fonts\")\n"
    "  (subpath \"/System/Library/Fonts/Supplemental\")\n"
    "  (subpath \"/System/Library/PrivateFrameworks/FontServices.framework\")\n"
    "  (subpath \"/System/Library/Frameworks\")\n"
    "  (subpath \"/System/Library/AssetsV2\")\n"
    "  (subpath \"/System/Cryptexes\")\n"
    "  (subpath \"/System/Volumes/Preboot/Cryptexes\")\n"
    "  (subpath \"/Library/Fonts\")\n"
    "  (subpath \"/usr/lib\")\n"
    "  (subpath \"/usr/share/icu\")\n"
    "  (literal \"/dev/urandom\")\n"
    "  (literal \"/dev/random\")\n"
    "  (literal \"/dev/null\")\n"
    "  (literal \"/private/var/run/syslog\"))\n"
    "(allow file-read-metadata)\n"
    "(allow file-map-executable\n"
    "  (subpath \"/System/Library\")\n"
    "  (subpath \"/System/Cryptexes\")\n"
    "  (subpath \"/usr/lib\"))\n";

int tiwut_macos_enter_sandbox(char *err_buf, size_t err_cap) {
    char *sb_err = NULL;
    int rc = sandbox_init(TIWUT_RENDERER_SBPL, 0, &sb_err);
    if (rc != 0) {
        if (err_buf && err_cap > 0) {
            const char *msg = sb_err ? sb_err : "unknown sandbox_init failure";
            snprintf(err_buf, err_cap, "%s", msg);
        }
        if (sb_err) {
            sandbox_free_error(sb_err);
        }
        return -1;
    }
    if (sb_err) {
        sandbox_free_error(sb_err);
    }
    return 0;
}
