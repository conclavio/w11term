# w11term-health-service-dependencies-v1
exec env LC_ALL=C SYSTEMD_COLORS=0 SYSTEMD_URLIFY=0 \
    systemctl --system --no-pager --no-ask-password --all \
    --property=Id,LoadState,Requires,Wants,Requisite,BindsTo,PartOf,Upholds \
    --property=RequiredBy,WantedBy,RequisiteOf,BoundBy,ConsistsOf,UpheldBy \
    --property=After,Before,Conflicts,ConflictedBy,Triggers,TriggeredBy \
    show -- "$1"
