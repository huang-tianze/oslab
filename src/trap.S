    .section .text.trap, "ax"
    .balign 4
    .global trap_entry
trap_entry:
    csrrw   sp, sscratch, sp
    beqz    sp, FromS
FromU:
    addi    sp, sp, -304                                                        // malloc a space for frame
    sd      t0, 40(sp)                                                          // save t0(x5)
    csrr    t0, sscratch                                                        // t0 = raw_sp
    sd      t0, 16(sp)                                                          // save raw_sp
    csrw    sscratch, zero                                                      // clear sscratch
    addi    t0, sp, 304                                                         // cal kernel_sp
    sd      t0, 288(sp)                                                         // save kernel_sp
    j       .Lcommon

FromS:
    csrrw   sp, sscratch, sp                                                    // at this time, sp == 0 so swap(sscratch,sp) to get kernel_sp
    addi    sp, sp, -304                                                        // malloc s space for frame
    sd      t0, 40(sp)                                                          // save t0
    addi    t0, sp, 304                                                         // get new kernel_sp
    sd      t0, 16(sp)                                                          // save new kernel_sp as sp
    sd      zero, 288(sp)                                                       // kernel_sp is zero

.Lcommon:
    sd      zero, 0(sp)                                                         // save common regs
    .irp n,1,3,4,6,7,8,9,10,11,12,13,14,15,16,17
    sd      x\n, (\n * 8)(sp)
    .endr
    .irp n,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    sd      x\n, (\n * 8)(sp)
    .endr

    csrr    t0, sstatus                                                        // save csrs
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
    call    dispatch                                                            // dispatch irq

    ld      t0, 256(sp)                                                         // reload csrs
    csrw    sstatus, t0
    ld      t0, 264(sp)
    csrw    sepc, t0
    ld      t0, 288(sp)
    csrw    sscratch, t0

    .irp n,1,3,4,6,7,8,9,10,11,12,13,14,15,16,17                                // reload common regs
    ld      x\n, (\n * 8)(sp)
    .endr
    .irp n,18,19,20,21,22,23,24,25,26,27,28,29,30,31
    ld      x\n, (\n * 8)(sp)
    .endr

    ld      t0, 40(sp)                                                          // get raw t0
    ld      sp, 16(sp)                                                          // get raw sp
    sret                                                                        // go back