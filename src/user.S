    .section .bss
    .balign 16
    .globl oslab_trap_stack
oslab_trap_stack:
    .space 16384

    .balign 8
oslab_saved_context:
    .space 144

    .section .text.oslab_user,"ax",@progbits
    .option push
    .option norvc
    .option norelax

    .balign 4
    .globl oslab_user_enter
    .type oslab_user_enter,@function
oslab_user_enter:
    la t0, oslab_saved_context
    sd ra, 0(t0)
    sd sp, 8(t0)
    sd gp, 16(t0)
    sd tp, 24(t0)
    sd s0, 32(t0)
    sd s1, 40(t0)
    sd s2, 48(t0)
    sd s3, 56(t0)
    sd s4, 64(t0)
    sd s5, 72(t0)
    sd s6, 80(t0)
    sd s7, 88(t0)
    sd s8, 96(t0)
    sd s9, 104(t0)
    sd s10, 112(t0)
    sd s11, 120(t0)
    csrr t1, satp
    sd t1, 128(t0)
    csrr t1, sstatus
    sd t1, 136(t0)

    csrw satp, a0
    sfence.vma
    fence.i

    csrw sepc, a1
    csrw sscratch, a3

    li t0, 0x100
    csrc sstatus, t0
    li t0, 0x20
    csrs sstatus, t0

    mv sp, a2
    .irp n,1,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
        li x\n, 0
    .endr
    sret
    .size oslab_user_enter, .-oslab_user_enter

    .balign 4
    .globl oslab_user_exit
    .type oslab_user_exit,@function
oslab_user_exit:
    la t0, oslab_saved_context
    ld t1, 136(t0)
    csrw sstatus, t1
    ld t1, 128(t0)
    csrw satp, t1
    sfence.vma
    csrw sscratch, zero

    ld ra, 0(t0)
    ld sp, 8(t0)
    ld gp, 16(t0)
    ld tp, 24(t0)
    ld s0, 32(t0)
    ld s1, 40(t0)
    ld s2, 48(t0)
    ld s3, 56(t0)
    ld s4, 64(t0)
    ld s5, 72(t0)
    ld s6, 80(t0)
    ld s7, 88(t0)
    ld s8, 96(t0)
    ld s9, 104(t0)
    ld s10, 112(t0)
    ld s11, 120(t0)
    ret
    .size oslab_user_exit, .-oslab_user_exit

    .balign 4
    .globl oslab_trap_entry
    .type oslab_trap_entry,@function
oslab_trap_entry:
    csrrw sp, sscratch, sp
    bnez sp, 1f
    csrrw sp, sscratch, zero
1:
    addi sp, sp, -304

    sd t0, 40(sp)

    csrr t0, sscratch
    beqz t0, 2f
    sd t0, 16(sp)
    addi t0, sp, 304
    sd t0, 288(sp)
    j 3f
2:
    addi t0, sp, 304
    sd t0, 16(sp)
    sd zero, 288(sp)
3:
    csrw sscratch, zero

    sd zero, 0(sp)
    sd ra, 8(sp)
    .irp n,3,4,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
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

    ld t0, 288(sp)
    beqz t0, 4f
    la t0, oslab_saved_context
    ld gp, 16(t0)
4:
    mv a0, sp
    call oslab_trap_dispatch

    ld t0, 256(sp)
    csrw sstatus, t0
    ld t0, 264(sp)
    csrw sepc, t0
    ld t0, 288(sp)
    csrw sscratch, t0

    ld ra, 8(sp)
    .irp n,3,4,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31
        ld x\n, (\n * 8)(sp)
    .endr
    ld t0, 40(sp)
    ld sp, 16(sp)
    sret
    .size oslab_trap_entry, .-oslab_trap_entry

    .option pop
    .section .note.GNU-stack,"",@progbits
