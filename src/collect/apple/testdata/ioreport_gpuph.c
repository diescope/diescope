#include <CoreFoundation/CoreFoundation.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>

typedef struct IOReportSubscription *IOReportSubscriptionRef;
typedef CFDictionaryRef IOReportSampleRef;
CFMutableDictionaryRef IOReportCopyChannelsInGroup(CFStringRef, CFStringRef, uint64_t, uint64_t, uint64_t);
IOReportSubscriptionRef IOReportCreateSubscription(void *, CFMutableDictionaryRef,
                                                   CFMutableDictionaryRef *, uint64_t, CFTypeRef);
CFDictionaryRef IOReportCreateSamples(IOReportSubscriptionRef, CFMutableDictionaryRef, CFTypeRef);
CFDictionaryRef IOReportCreateSamplesDelta(CFDictionaryRef, CFDictionaryRef, CFTypeRef);
CFStringRef IOReportChannelGetGroup(IOReportSampleRef);
CFStringRef IOReportChannelGetSubGroup(IOReportSampleRef);
CFStringRef IOReportChannelGetChannelName(IOReportSampleRef);
int32_t IOReportStateGetCount(IOReportSampleRef);
CFStringRef IOReportStateGetNameForIndex(IOReportSampleRef, int32_t);
int64_t IOReportStateGetResidency(IOReportSampleRef, int32_t);
void IOReportIterate(CFDictionaryRef, int (^)(IOReportSampleRef));

static void str(CFStringRef s, char *buf, size_t n) {
    buf[0] = 0;
    if (s) CFStringGetCString(s, buf, n, kCFStringEncodingUTF8);
}

int main(int argc, char **argv) {
    int interval_ms = argc > 1 ? atoi(argv[1]) : 100;
    int count = argc > 2 ? atoi(argv[2]) : 100;
    CFMutableDictionaryRef ch = IOReportCopyChannelsInGroup(CFSTR("GPU Stats"), CFSTR("GPU Performance States"), 0, 0, 0);
    if (!ch) { fprintf(stderr, "no GPU Stats / GPU Performance States channels\n"); return 2; }
    CFMutableDictionaryRef subbed = NULL;
    IOReportSubscriptionRef sub = IOReportCreateSubscription(NULL, ch, &subbed, 0, NULL);
    if (!sub) { fprintf(stderr, "subscription failed\n"); return 1; }
    CFDictionaryRef prev = IOReportCreateSamples(sub, subbed, NULL);
    uint64_t tprev = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW);
    for (int k = 0; k <= count; k++) {
        usleep(interval_ms * 1000);
        CFDictionaryRef cur = IOReportCreateSamples(sub, subbed, NULL);
        uint64_t t = clock_gettime_nsec_np(CLOCK_MONOTONIC_RAW);
        CFDictionaryRef d = IOReportCreateSamplesDelta(prev, cur, NULL);
        CFRelease(prev);
        prev = cur;
        char names_buf[2048] = "", values_buf[2048] = "";
        __block long long sum = 0;
        char *names = names_buf, *values = values_buf;
        __block int found = 0;
        IOReportIterate(d, ^int(IOReportSampleRef c) {
            char g[64], sg[64], n[64];
            str(IOReportChannelGetGroup(c), g, sizeof g);
            str(IOReportChannelGetSubGroup(c), sg, sizeof sg);
            str(IOReportChannelGetChannelName(c), n, sizeof n);
            if (k == 0) fprintf(stderr, "saw: %s / %s / %s\n", g, sg, n);
            if (strcmp(g, "GPU Stats") != 0 || strcmp(n, "GPUPH") != 0) return 0;
            found = 1;
            for (int i = 0; i < IOReportStateGetCount(c); i++) {
                char st[32];
                str(IOReportStateGetNameForIndex(c, i), st, sizeof st);
                size_t a = strlen(names), b = strlen(values);
                snprintf(names + a, sizeof names_buf - a, ",%s", st);
                long long r = IOReportStateGetResidency(c, i);
                sum += r;
                snprintf(values + b, sizeof values_buf - b, ",%lld", r);
            }
            return 0;
        });
        CFRelease(d);
        if (!found) { fprintf(stderr, "channel GPU Stats / * / GPUPH not in the delta\n"); return 2; }
        if (k == 0) printf("dt_ns,sum%s\n", names);
        printf("%llu,%lld%s\n", (unsigned long long)(t - tprev), sum, values);
        fflush(stdout);
        tprev = t;
    }
    return 0;
}
