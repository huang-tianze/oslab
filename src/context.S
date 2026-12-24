    .section .text.context, "ax"
    .balign 4
    .global switch_context

    .type switch_context, @function
switch_context:
    sd ra, 0(a0)
    sd sp, 8(a0)

    .irp n,0,1,2,3,4,5,6,7,8,9,10,11
    sd s\n, (\n * 8 + 16)(a0)
    .endr

    ld ra, 0(a1)
    ld sp, 8(a1)
    .irp n,0,1,2,3,4,5,6,7,8,9,10,11
    ld s\n, (\n * 8 + 16)(a1)
    .endr

    ret


    .balign 4
    .global user_bootstrap
    .type user_bootstrap, @function
user_bootstrap:
    csrw sepc, s0
    csrw sscratch, s3

    li t0, 0x122
    csrc sstatus, t0
    li t0, 0x020
    csrs sstatus, t0

    fence.i

    mv gp, s2
    mv sp, s1

    mv a0, s4

    mv ra, zero
    mv tp, zero
    .irp n,2,3,4,5,6,7
    mv a\n, zero
    .endr
    .irp n,0,1,2,3,4,5,6
    mv t\n, zero
    .endr
    .irp n,0,1,2,3,4,5,6,7,8,9,10,11
    mv s\n, zero
    .endr

    addi a1, sp, 8
    sret