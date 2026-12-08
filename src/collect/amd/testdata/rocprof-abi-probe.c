#include <rocprofiler-sdk/rocprofiler.h>
#include <rocprofiler-sdk/version.h>
#include <stddef.h>
#include <stdio.h>

#define SIZE(t) printf("size " #t " %zu\n", sizeof(t))
#define OFF(t, m) printf("offset " #t "." #m " %zu\n", offsetof(t, m))
#define VAL(v) printf("value " #v " %d\n", (int)(v))

int main(void) {
    printf("version %d.%d.%d\n", ROCPROFILER_VERSION_MAJOR, ROCPROFILER_VERSION_MINOR,
           ROCPROFILER_VERSION_PATCH);
    SIZE(rocprofiler_agent_v0_t);
    OFF(rocprofiler_agent_v0_t, size);
    OFF(rocprofiler_agent_v0_t, id);
    OFF(rocprofiler_agent_v0_t, type);
    OFF(rocprofiler_agent_v0_t, num_xcc);
    OFF(rocprofiler_agent_v0_t, cu_count);
    OFF(rocprofiler_agent_v0_t, location_id);
    OFF(rocprofiler_agent_v0_t, domain);
    OFF(rocprofiler_agent_v0_t, name);
    SIZE(rocprofiler_counter_info_v1_t);
    OFF(rocprofiler_counter_info_v1_t, size);
    OFF(rocprofiler_counter_info_v1_t, name);
    OFF(rocprofiler_counter_info_v1_t, dimensions_instances_count);
    SIZE(rocprofiler_counter_record_t);
    OFF(rocprofiler_counter_record_t, id);
    OFF(rocprofiler_counter_record_t, counter_value);
    SIZE(rocprofiler_user_data_t);
    SIZE(rocprofiler_callback_thread_t);
    VAL(ROCPROFILER_STATUS_SUCCESS);
    VAL(ROCPROFILER_STATUS_ERROR_HSA_NOT_LOADED);
    VAL(ROCPROFILER_AGENT_INFO_VERSION_0);
    VAL(ROCPROFILER_AGENT_TYPE_GPU);
    VAL(ROCPROFILER_COUNTER_INFO_VERSION_1);
    VAL(ROCPROFILER_COUNTER_FLAG_NONE);
    VAL(ROCPROFILER_BUFFER_POLICY_LOSSLESS);
    SIZE(rocprofiler_agent_type_t);
    SIZE(rocprofiler_status_t);
    return 0;
}
