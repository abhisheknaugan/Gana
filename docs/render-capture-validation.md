# Render capture validation

Compare an RGB floating-point PFM capture with an 8-bit binary P6 PPM display capture using the CPU reference tone mapping curve.

```powershell
python tools/render_capture.py scene.pfm display.ppm --exposure 0 --max-rmse 0.02 --heatmap error.ppm
```

The inputs must have identical dimensions and represent the same frame and camera. PFM rows are read bottom-up, and its scale and byte order are respected. HDR channels must be finite and nonnegative. PPM channels are interpreted as normalized sRGB. Captures are limited to 8,294,400 pixels.

The command prints JSON containing mean absolute error, root mean square error, and maximum channel error in normalized sRGB units. Exit code 0 indicates success, 1 indicates an exceeded RMSE threshold, and 2 indicates invalid arguments or input. The example threshold is illustrative and should be calibrated against a known capture.

Use `--region X Y W H` to restrict metrics to a rectangle measured from the top-left. The optional grayscale heatmap covers the entire image. Brighter pixels indicate larger maximum channel errors.

The tool compares supplied files. It does not capture frames or establish that the GPU compositor matches the reference. Run its tests with `python -m unittest discover -s tools -p test_render_capture.py`.

## Reference images and editor consistency

Generate deterministic test captures in a new directory

```powershell
python tools/generate_render_fixtures.py capture-fixtures
python tools/render_capture.py capture-fixtures/ramp.pfm capture-fixtures/ramp.ppm --max-rmse 0.003
```

The generator writes paired HDR and quantized sRGB images for a grayscale ramp, color patches, and a high-contrast checker. These are synthetic inputs, and the generated directory must not already exist.

Convert a saved PFM independently with the desired exposure

```powershell
python tools/make_render_reference.py scene.pfm reference.ppm --exposure 1
```

Compare two already encoded display captures without applying tone mapping again

```powershell
python tools/render_capture.py editor.ppm runtime.ppm --display-reference --max-rmse 0.02 --heatmap difference.ppm
```

Use the same scene, camera, resolution, and frame state for both captures. Display comparisons do not accept exposure changes. These commands support manual capture comparison and do not themselves launch the editor or game.
