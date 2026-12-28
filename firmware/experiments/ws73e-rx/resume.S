# WS73E USB E / SDK 1.10.113 only. RV32IMC, stock addresses.
# Offset zero below is 0x407ba6. External routines are original firmware.
# Only [stop_cleanup,stop_drain) and [resume_body,resume_tail) are emitted
# into the trial image. All other labels describe the existing layout.
.option rvc
.option norelax
.text
release_and_finish:                 # existing free(request) + finish in stock
.org 0x407cf0 - 0x407ba6
allocate:
.org 0x407f3a - 0x407ba6
usb_context:
.org 0x4081cc - 0x407ba6
stop_xfer:
.org 0x4081e4 - 0x407ba6
stop_cleanup:
    # Use the existing helper for the same release(ctx+12) and finish
    # operations. The remaining ten bytes hold the resume guard.
    c.mv a0,s0
    c.jal release_and_finish
    addi s1,s0,460
    c.j stop_drain
before_resume:
    # The stop callback sets this flag and cancels the queued request.
    # A second resume without a preceding stop would overwrite its owner.
    lbu a5,474(s0)
    c.bnez a5,arm
    c.jal stop_xfer
    c.j arm

stop_drain:
.org 0x408230 - 0x407ba6
resume_body:
    # Keep the vendor register-save prologue and original submit/return tail.
    c.jal usb_context
    c.beqz a0,fail
    c.mv s0,a0
    c.j before_resume
arm:
    sb zero,474(s0)
    sb zero,472(s0)
    c.mv a0,s0
    c.jal allocate

resume_tail:
    # Layout only. The loader never writes this padding or the placeholder.
.space 22
fail:
    nop
