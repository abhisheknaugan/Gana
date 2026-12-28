# Sky and water rendering

The shared sky shader uses a warped cloud field and a directional density probe for cloud shading. Coverage and lighting controls remain scene driven. This is a procedural approximation and does not provide volumetric cloud scattering.

The runtime material renderer recognizes the built-in water mesh and samples the scene's authored wave spectrum in local coordinates. The shader filters waves smaller than a pixel and uses a water Fresnel reflectance of 0.02. Wave parameters are uploaded when they change. The surface remains geometrically planar in this path and the shader clock runs from material-program creation.

Water also samples the procedural cloud field along the reflected direction using scene cloud coverage. The editor sky now binds its coverage setting. The reflection has no scene geometry and may be expensive on large water surfaces.

## Verification

The editor `--sky-smoke-test` compiles and measures the shared sky shader. The `--runtime-tone-map-smoke-test` exercises water shading through the runtime scene renderer and checks that switching to an empty wave spectrum restores the original pixels. Both passed on the local NVIDIA OpenGL 4.6 context. Visual quality across other GPUs and large scenes remains unqualified.
