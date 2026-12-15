.arch armv7a

.section .vitalink.fstubs.SceVideodecLowDelayUser,"ax",%progbits

	.align 4
	.global sceAvcdecSetLowDelayModeNongameapp_ld
	.type sceAvcdecSetLowDelayModeNongameapp_ld, %function
sceAvcdecSetLowDelayModeNongameapp_ld:
.if GEN_WEAK_EXPORTS
	.word 0x00000008
.else
	.word 0x00000000
.endif
	.word 0x6354EEFF
	.word 0xD57F82C1
	.align 4

@ Public configuration import, same NID as upstream v0.5.46.
.section .vitalink.fstubs.SceVideodecUser,"ax",%progbits
	.align 4
	.global sceVideodecSetConfig_ld
	.type sceVideodecSetConfig_ld, %function
sceVideodecSetConfig_ld:
.if GEN_WEAK_EXPORTS
	.word 0x00000008
.else
	.word 0x00000000
.endif
	.word 0x163C3727
	.word 0x9B871779
	.align 4
