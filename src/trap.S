    .section .text.trap, "ax"
    .balign 4
    .global trap_entry
trap_entry:
    addi    sp, sp, -304
    sd      t0, 40(sp)
    addi    t0, sp, 304
    sd      t0, 16(sp)
    sd      zero, 0(sp)
    
    .irp n,1,3,4,6,7,8,9,10,11,12,13,14,15,16,17
    sd x\n, (\n * 8)(sp)
    .endr
    .irp n,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    sd x\n, (\n * 8)(sp)
    .endr

    csrr t0, sstatus
    sd t0, 256(sp)
    csrr t0, sepc
    sd t0, 264(sp)
    csrr t0, scause
    sd t0, 272(sp)
    csrr t0, stval
    sd t0, 280(sp)
    sd zero, 288(sp)
    mv a0, sp
    call dispatch

    ld t0, 256(sp)
    csrw sstatus, t0
    ld t0, 264(sp)
    csrw sepc, t0

    .irp n,1,3,4,6,7,8,9,10,11,12,13,14,15,16,17
    ld x\n, (\n * 8)(sp)
    .endr
    .irp n,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    ld x\n, (\n * 8)(sp)
    .endr

    ld t0, 40(sp)
    ld sp, 16(sp)
    sret