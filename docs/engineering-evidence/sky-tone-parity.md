# Sky tone mapping parity

The shared procedural sky now applies the compositor's peak highlight
compression before sRGB encoding when rendered directly to the display. The
linear HDR path remains uncompressed until compositing. This keeps the fallback
sky consistent when an HDR target cannot be allocated.

The Windows editor's terrain profile runs a GL readback comparison before
profiling. It renders the same sky into the display and a floating-point HDR
target, with bloom and antialiasing disabled. Three pixel locations are checked
at exposure values of -3, 0 and 2 and cloud coverage values of 0 and 0.7.

The release editor run on NVIDIA GeForce RTX 4070, driver 621.14, OpenGL 4.6,
passed all 18 comparisons within three 8-bit channel levels. The same run
completed the terrain profile and reported GL error 0. Run the check with
`gana_editor.exe --terrain-profile` on Windows with a working GL context.

The profile also compares the editor's direct sky against the runtime sky
program and runtime HDR compositor. Two camera orientations, including roll,
three exposures and two cloud settings produced 36 matching pixel samples
within the same tolerance on the device above. Runtime sky exposure is applied
before compositing, so the comparison uses zero additional compositor exposure.

This covers sky rendering only. It does not qualify full editor and player
image parity, bloom, display calibration or other GPUs.
