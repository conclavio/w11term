# w11term-health-service-details-v1
exec env TZ=UTC0 LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 \
    systemctl --system --no-pager --no-ask-password \
    --property=Id,Names,Description,LoadState,ActiveState,SubState,Result,MainPID,InvocationID,ExecMainCode,ExecMainStatus,NRestarts,ExecMainStartTimestamp,ExecMainExitTimestamp \
    --property=Type,Restart,UnitFileState,FragmentPath,DropInPaths,ControlGroup,MemoryCurrent,CPUUsageNSec,TasksCurrent \
    --property=StatusText,StatusErrno,NeedDaemonReload \
    --property=MemoryPeak,MemoryHigh,EffectiveMemoryHigh,MemoryMax,EffectiveMemoryMax,MemorySwapCurrent,MemorySwapPeak,MemorySwapMax,TasksMax,EffectiveTasksMax \
    --property=User,Group,DynamicUser,WorkingDirectory,RootDirectory,RootImage,RootDirectoryFileDescriptor,RootMStack \
    show -- "$1"
