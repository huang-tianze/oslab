    .section .text.trap, "ax"
    .balign 4
    .global trap_entry
trap_entry:
    csrrw   sp, sscratch, sp
    beqz    sp, FromS
FromU:
    addi    sp, sp, -304
    sd      t0, 40(sp)
    csrr    t0, sscratch
    sd      t0, 16(sp)
    csrw    sscratch, zero
    addi    t0, sp, 304
    sd      t0, 288(sp)
    j       .Lcommon

FromS:
    csrrw   sp, sscratch, sp
    addi    sp, sp, -304
    sd      t0, 40(sp)
    addi    t0, sp, 304
    sd      t0, 16(sp)
    sd      zero, 288(sp)

.Lcommon:
    sd      zero, 0(sp)
    .irp n,1,3,4,6,7,8,9,10,11,12,13,14,15,16,17
    sd      x\n, (\n * 8)(sp)
    .endr
    .irp n,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    sd      x\n, (\n * 8)(sp)
    .endr

    csrr    t0, sstatus
    sd      t0, 256(sp)
    csrr    t0, sepc
    sd      t0, 264(sp)
    csrr    t0, scause
    sd      t0, 272(sp)
    csrr    t0, stval
    sd      t0, 280(sp)

    .option push
    .option norelax
    lla     gp, __global_pointer$
    .option pop
    mv      tp, zero

    mv      a0, sp
    call    dispatch

    ld      t0, 256(sp)
    csrw    sstatus, t0
    ld      t0, 264(sp)
    csrw    sepc, t0
    ld      t0, 288(sp)
    csrw    sscratch, t0

    .irp n,1,3,4,6,7,8,9,10,11,12,13,14,15,16,17
    ld      x\n, (\n * 8)(sp)
    .endr
    .irp n,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    ld      x\n, (\n * 8)(sp)
    .endr

    ld      t0, 40(sp)
    ld      sp, 16(sp)
    sret

    .balign 4
    .global enter_user
    .type enter_user, @function
enter_user:
    sd      zero, 0(a4)
    sd      sp, 16(a4)
    sd      t0, 40(a4)
    .irp n,1,3,4,6,7,8,9,10,11,12,13,14,15,16,17
    sd      x\n, (\n * 8)(a4)
    .endr
    .irp n,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    sd      x\n, (\n * 8)(a4)
    .endr

    csrrci  t0, sstatus, 2
    sd      t0, 256(a4)
    csrr    t0, satp
    sd      t0, 264(a4)

    beq     t0, a0, .Lsame_root
    csrw    satp, a0
    sfence.vma
.Lsame_root:
    fence.i
    li      t0, 0x100
    csrc    sstatus, t0
    li      t0, 0x20
    csrs    sstatus, t0
    csrw    sepc, a1
    csrw    sscratch, a3
    mv      sp, a2

    .irp n,1,3,4,6,7,8,9,10,11,12,13,14,15,16,17
    mv      x\n, zero
    .endr
    .irp n,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    mv      x\n, zero
    .endr
    mv      t0, zero
    sret

    .global __oslab_resume
__oslab_resume:
    ret