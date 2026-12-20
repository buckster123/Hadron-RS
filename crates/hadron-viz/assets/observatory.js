// Hadron-RS 3D Synchrotron Collider Observatory (`D20`)
// Airgap-safe Dual 3D GPU Pipeline: WebGPU WGSL (primary) -> WebGL2 GLSL ES 3.0 (automatic fallback).
(() => {
  "use strict";

  const TAU = Math.PI * 2.0;
  const FLOATS_PER_VERT = 11; // px, py, pz, nx, ny, nz, r, g, b, a, emissive
  const MAX_VERTS = 120000;

  const urlParams = new URLSearchParams(window.location.search);
  const authToken = urlParams.get("token") || "";

  const state = {
    runs: [],
    currentRunId: urlParams.get("run") || "latest",
    scene: null,
    hud: null,
    maxSeq: 1,
    appliedSeq: null, // null = latest
    playing: true,
    speed: 1.0,
    simTimeSec: 4.2,
    lastFrameMs: performance.now(),
    selectedParticleId: null,
    spotlightDeckId: null,
    liveSse: true,
    sseSource: null,
    sseReloadTimer: null,
    gpuBackend: "probing",
    camera: {
      yaw: -0.62,
      pitch: 0.54,
      distance: 88.0,
      fovY: 0.72,
      target: [0.0, -6.0, 0.0],
      goalTarget: [0.0, -6.0, 0.0],
      goalYaw: null,
      goalPitch: null,
      goalDistance: null,
    },
    projectedParticles: [],
  };

  // Precomputed unit sphere & unit circle tables for zero-GC 60-120 FPS procedural 3D meshes.
  const SPHERE_TRIS = buildUnitSphere(10, 14);
  const STARS = buildStarfield(240);

  function buildUnitSphere(latSegs, lonSegs) {
    const tris = [];
    for (let i = 0; i < latSegs; i++) {
      const th0 = Math.PI * (i / latSegs);
      const th1 = Math.PI * ((i + 1) / latSegs);
      for (let j = 0; j < lonSegs; j++) {
        const ph0 = TAU * (j / lonSegs);
        const ph1 = TAU * ((j + 1) / lonSegs);
        const p00 = sph(th0, ph0);
        const p10 = sph(th1, ph0);
        const p11 = sph(th1, ph1);
        const p01 = sph(th0, ph1);
        tris.push(p00, p10, p11, p00, p11, p01);
      }
    }
    return tris;
  }

  function sph(th, ph) {
    const st = Math.sin(th);
    return [st * Math.cos(ph), Math.cos(th), st * Math.sin(ph)];
  }

  function buildStarfield(count) {
    let seed = 0x48414452;
    const next = () => {
      seed = (Math.imul(seed, 1664525) + 1013904223) >>> 0;
      return seed / 4294967296.0;
    };
    const out = [];
    for (let i = 0; i < count; i++) {
      const th = Math.acos(2.0 * next() - 1.0);
      const ph = TAU * next();
      const r = 135.0 + 95.0 * next();
      const c = i % 5 === 0 ? [0.22, 0.74, 0.97] : (i % 9 === 0 ? [0.96, 0.62, 0.12] : [0.75, 0.84, 0.96]);
      out.push({
        pos: [r * Math.sin(th) * Math.cos(ph), r * Math.cos(th) * 0.65 - 12.0, r * Math.sin(th) * Math.sin(ph)],
        size: 0.24 + 0.34 * next(),
        rgb: c,
      });
    }
    return out;
  }

  // =========================================================================
  // Dynamic 3D Mesh Batcher (Opaque Lit Solids + Additive Plasma Bloom)
  // =========================================================================
  class GeometryBatch {
    constructor(maxVerts) {
      this.data = new Float32Array(maxVerts * FLOATS_PER_VERT);
      this.count = 0;
      this.maxVerts = maxVerts;
    }
    reset() {
      this.count = 0;
    }
    pushVert(px, py, pz, nx, ny, nz, r, g, b, a, emissive) {
      if (this.count >= this.maxVerts) return;
      const o = this.count * FLOATS_PER_VERT;
      const d = this.data;
      d[o] = px; d[o + 1] = py; d[o + 2] = pz;
      d[o + 3] = nx; d[o + 4] = ny; d[o + 5] = nz;
      d[o + 6] = r; d[o + 7] = g; d[o + 8] = b;
      d[o + 9] = a; d[o + 10] = emissive;
      this.count++;
    }
    addSphere(cx, cy, cz, radius, rgb, alpha, emissive) {
      for (let i = 0; i < SPHERE_TRIS.length; i++) {
        const n = SPHERE_TRIS[i];
        this.pushVert(
          cx + n[0] * radius,
          cy + n[1] * radius,
          cz + n[2] * radius,
          n[0], n[1], n[2],
          rgb[0], rgb[1], rgb[2], alpha, emissive
        );
      }
    }
    addTorus(cx, cy, cz, majorR, tubeR, majorSegs, tubeSegs, rgb, alpha, emissive) {
      for (let i = 0; i < majorSegs; i++) {
        const u0 = TAU * (i / majorSegs);
        const u1 = TAU * ((i + 1) / majorSegs);
        const cu0 = Math.cos(u0), su0 = Math.sin(u0);
        const cu1 = Math.cos(u1), su1 = Math.sin(u1);
        for (let j = 0; j < tubeSegs; j++) {
          const v0 = TAU * (j / tubeSegs);
          const v1 = TAU * ((j + 1) / tubeSegs);
          const p00 = torusPt(cx, cy, cz, majorR, tubeR, cu0, su0, v0);
          const p10 = torusPt(cx, cy, cz, majorR, tubeR, cu1, su1, v0);
          const p11 = torusPt(cx, cy, cz, majorR, tubeR, cu1, su1, v1);
          const p01 = torusPt(cx, cy, cz, majorR, tubeR, cu0, su0, v1);
          this.pushTriPts(p00, p10, p11, rgb, alpha, emissive);
          this.pushTriPts(p00, p11, p01, rgb, alpha, emissive);
        }
      }
    }
    addTubeSegment(a, b, rA, rB, sides, rgb, alphaA, alphaB, emissive) {
      const dx = b[0] - a[0], dy = b[1] - a[1], dz = b[2] - a[2];
      const len = Math.hypot(dx, dy, dz);
      if (len < 1e-4) return;
      const fwd = [dx / len, dy / len, dz / len];
      let up = Math.abs(fwd[1]) < 0.9 ? [0, 1, 0] : [1, 0, 0];
      const right = norm3(cross3(fwd, up));
      up = norm3(cross3(right, fwd));

      for (let i = 0; i < sides; i++) {
        const t0 = TAU * (i / sides);
        const t1 = TAU * ((i + 1) / sides);
        const n0 = [
          right[0] * Math.cos(t0) + up[0] * Math.sin(t0),
          right[1] * Math.cos(t0) + up[1] * Math.sin(t0),
          right[2] * Math.cos(t0) + up[2] * Math.sin(t0),
        ];
        const n1 = [
          right[0] * Math.cos(t1) + up[0] * Math.sin(t1),
          right[1] * Math.cos(t1) + up[1] * Math.sin(t1),
          right[2] * Math.cos(t1) + up[2] * Math.sin(t1),
        ];
        const p00 = [a[0] + n0[0] * rA, a[1] + n0[1] * rA, a[2] + n0[2] * rA];
        const p01 = [a[0] + n1[0] * rA, a[1] + n1[1] * rA, a[2] + n1[2] * rA];
        const p11 = [b[0] + n1[0] * rB, b[1] + n1[1] * rB, b[2] + n1[2] * rB];
        const p10 = [b[0] + n0[0] * rB, b[1] + n0[1] * rB, b[2] + n0[2] * rB];

        this.pushVert(p00[0], p00[1], p00[2], n0[0], n0[1], n0[2], rgb[0], rgb[1], rgb[2], alphaA, emissive);
        this.pushVert(p10[0], p10[1], p10[2], n0[0], n0[1], n0[2], rgb[0], rgb[1], rgb[2], alphaB, emissive);
        this.pushVert(p11[0], p11[1], p11[2], n1[0], n1[1], n1[2], rgb[0], rgb[1], rgb[2], alphaB, emissive);

        this.pushVert(p00[0], p00[1], p00[2], n0[0], n0[1], n0[2], rgb[0], rgb[1], rgb[2], alphaA, emissive);
        this.pushVert(p11[0], p11[1], p11[2], n1[0], n1[1], n1[2], rgb[0], rgb[1], rgb[2], alphaB, emissive);
        this.pushVert(p01[0], p01[1], p01[2], n1[0], n1[1], n1[2], rgb[0], rgb[1], rgb[2], alphaA, emissive);
      }
    }
    pushTriPts(a, b, c, rgb, alpha, emissive) {
      this.pushVert(a.p[0], a.p[1], a.p[2], a.n[0], a.n[1], a.n[2], rgb[0], rgb[1], rgb[2], alpha, emissive);
      this.pushVert(b.p[0], b.p[1], b.p[2], b.n[0], b.n[1], b.n[2], rgb[0], rgb[1], rgb[2], alpha, emissive);
      this.pushVert(c.p[0], c.p[1], c.p[2], c.n[0], c.n[1], c.n[2], rgb[0], rgb[1], rgb[2], alpha, emissive);
    }
  }

  function torusPt(cx, cy, cz, R, r, cu, su, v) {
    const cv = Math.cos(v), sv = Math.sin(v);
    const nx = cv * cu, ny = sv, nz = cv * su;
    return {
      p: [cx + (R + r * cv) * cu, cy + r * sv, cz + (R + r * cv) * su],
      n: [nx, ny, nz],
    };
  }

  const opaqueBatch = new GeometryBatch(MAX_VERTS);
  const additiveBatch = new GeometryBatch(MAX_VERTS);

  // =========================================================================
  // Backend 1: WebGPU WGSL Renderer
  // =========================================================================
  const WGSL_SHADER = `
struct Uniforms {
  viewProj : mat4x4<f32>,
  eyeAndTime : vec4<f32>,
};
@group(0) @binding(0) var<uniform> u : Uniforms;

struct VSIn {
  @location(0) pos : vec3<f32>,
  @location(1) norm : vec3<f32>,
  @location(2) color : vec4<f32>,
  @location(3) emissive : f32,
};

struct VSOut {
  @builtin(position) clipPos : vec4<f32>,
  @location(0) worldPos : vec3<f32>,
  @location(1) worldNorm : vec3<f32>,
  @location(2) color : vec4<f32>,
  @location(3) emissive : f32,
};

@vertex
fn vs_main(in : VSIn) -> VSOut {
  var out : VSOut;
  out.clipPos = u.viewProj * vec4<f32>(in.pos, 1.0);
  out.worldPos = in.pos;
  out.worldNorm = in.norm;
  out.color = in.color;
  out.emissive = in.emissive;
  return out;
}

@fragment
fn fs_opaque(in : VSOut) -> @location(0) vec4<f32> {
  let n = normalize(in.worldNorm);
  let v = normalize(u.eyeAndTime.xyz - in.worldPos);
  let l1 = normalize(vec3<f32>(0.45, 0.82, 0.35));
  let l2 = normalize(vec3<f32>(-0.55, -0.30, -0.75));
  let diff = max(dot(n, l1), 0.0) * 0.68 + max(dot(n, l2), 0.0) * 0.24 + 0.22;
  let fresnel = pow(1.0 - max(dot(n, v), 0.0), 2.4);
  let h = normalize(l1 + v);
  let spec = pow(max(dot(n, h), 0.0), 36.0) * 0.55;
  let lit = in.color.rgb * (diff + in.emissive * 0.85) + in.color.rgb * fresnel * 0.95 + vec3<f32>(spec);
  return vec4<f32>(lit, in.color.a);
}

@fragment
fn fs_additive(in : VSOut) -> @location(0) vec4<f32> {
  let n = normalize(in.worldNorm);
  let v = normalize(u.eyeAndTime.xyz - in.worldPos);
  let core = 0.45 + 0.55 * max(dot(n, v), 0.0);
  let rgb = in.color.rgb * (in.emissive * core) * in.color.a;
  return vec4<f32>(rgb, in.color.a);
}
`;

  async function initWebGPU(canvas) {
    if (!navigator.gpu) return null;
    try {
      const adapter = await navigator.gpu.requestAdapter();
      if (!adapter) return null;
      const device = await adapter.requestDevice();
      const ctx = canvas.getContext("webgpu");
      if (!ctx) return null;
      const format = navigator.gpu.getPreferredCanvasFormat();
      ctx.configure({ device, format, alphaMode: "premultiplied" });

      const module = device.createShaderModule({ code: WGSL_SHADER });
      const uniformBuf = device.createBuffer({
        size: 80,
        usage: GPUBufferUsage.UNIFORM | GPUBufferUsage.COPY_DST,
      });
      const vstride = FLOATS_PER_VERT * 4;
      const vlayout = [{
        arrayStride: vstride,
        attributes: [
          { shaderLocation: 0, offset: 0, format: "float32x3" },
          { shaderLocation: 1, offset: 12, format: "float32x3" },
          { shaderLocation: 2, offset: 24, format: "float32x4" },
          { shaderLocation: 3, offset: 40, format: "float32" },
        ],
      }];

      const bindLayout = device.createBindGroupLayout({
        entries: [{ binding: 0, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: "uniform" } }],
      });
      const pipeLayout = device.createPipelineLayout({ bindGroupLayouts: [bindLayout] });
      const bindGroup = device.createBindGroup({
        layout: bindLayout,
        entries: [{ binding: 0, resource: { buffer: uniformBuf } }],
      });

      const opaquePipe = device.createRenderPipeline({
        layout: pipeLayout,
        vertex: { module, entryPoint: "vs_main", buffers: vlayout },
        fragment: {
          module,
          entryPoint: "fs_opaque",
          targets: [{
            format,
            blend: {
              color: { srcFactor: "src-alpha", dstFactor: "one-minus-src-alpha", operation: "add" },
              alpha: { srcFactor: "one", dstFactor: "one-minus-src-alpha", operation: "add" },
            },
          }],
        },
        primitive: { topology: "triangle-list", cullMode: "none" },
        depthStencil: { format: "depth24plus", depthWriteEnabled: true, depthCompare: "less" },
      });

      const additivePipe = device.createRenderPipeline({
        layout: pipeLayout,
        vertex: { module, entryPoint: "vs_main", buffers: vlayout },
        fragment: {
          module,
          entryPoint: "fs_additive",
          targets: [{
            format,
            blend: {
              color: { srcFactor: "one", dstFactor: "one", operation: "add" },
              alpha: { srcFactor: "one", dstFactor: "one", operation: "add" },
            },
          }],
        },
        primitive: { topology: "triangle-list", cullMode: "none" },
        depthStencil: { format: "depth24plus", depthWriteEnabled: false, depthCompare: "less-equal" },
      });

      const opaqueVBuf = device.createBuffer({
        size: MAX_VERTS * vstride,
        usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST,
      });
      const additiveVBuf = device.createBuffer({
        size: MAX_VERTS * vstride,
        usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST,
      });

      let depthTex = null;
      let depthW = 0, depthH = 0;
      const uniformScratch = new Float32Array(20);

      return {
        name: "WebGPU WGSL",
        render(vpMat, eye, timeSec) {
          const w = canvas.width, h = canvas.height;
          if (w === 0 || h === 0) return;
          if (!depthTex || depthW !== w || depthH !== h) {
            if (depthTex) depthTex.destroy();
            depthTex = device.createTexture({
              size: [w, h],
              format: "depth24plus",
              usage: GPUTextureUsage.RENDER_ATTACHMENT,
            });
            depthW = w; depthH = h;
          }

          uniformScratch.set(vpMat, 0);
          uniformScratch[16] = eye[0];
          uniformScratch[17] = eye[1];
          uniformScratch[18] = eye[2];
          uniformScratch[19] = timeSec;
          device.queue.writeBuffer(uniformBuf, 0, uniformScratch);

          if (opaqueBatch.count > 0) {
            device.queue.writeBuffer(opaqueVBuf, 0, opaqueBatch.data, 0, opaqueBatch.count * FLOATS_PER_VERT);
          }
          if (additiveBatch.count > 0) {
            device.queue.writeBuffer(additiveVBuf, 0, additiveBatch.data, 0, additiveBatch.count * FLOATS_PER_VERT);
          }

          const encoder = device.createCommandEncoder();
          const pass = encoder.beginRenderPass({
            colorAttachments: [{
              view: ctx.getCurrentTexture().createView(),
              clearValue: { r: 0.012, g: 0.022, b: 0.055, a: 1.0 },
              loadOp: "clear",
              storeOp: "store",
            }],
            depthStencilAttachment: {
              view: depthTex.createView(),
              depthClearValue: 1.0,
              depthLoadOp: "clear",
              depthStoreOp: "store",
            },
          });

          pass.setBindGroup(0, bindGroup);
          if (opaqueBatch.count > 0) {
            pass.setPipeline(opaquePipe);
            pass.setVertexBuffer(0, opaqueVBuf);
            pass.draw(opaqueBatch.count);
          }
          if (additiveBatch.count > 0) {
            pass.setPipeline(additivePipe);
            pass.setVertexBuffer(0, additiveVBuf);
            pass.draw(additiveBatch.count);
          }
          pass.end();
          device.queue.submit([encoder.finish()]);
        },
      };
    } catch (_err) {
      return null;
    }
  }

  // =========================================================================
  // Backend 2: WebGL2 GLSL ES 3.0 Automatic Fallback Renderer
  // =========================================================================
  const GLSL_VS = `#version 300 es
precision highp float;
layout(location = 0) in vec3 a_pos;
layout(location = 1) in vec3 a_norm;
layout(location = 2) in vec4 a_color;
layout(location = 3) in float a_emissive;

uniform mat4 u_viewProj;

out vec3 v_pos;
out vec3 v_norm;
out vec4 v_color;
out float v_emissive;

void main() {
  gl_Position = u_viewProj * vec4(a_pos, 1.0);
  v_pos = a_pos;
  v_norm = a_norm;
  v_color = a_color;
  v_emissive = a_emissive;
}
`;

  const GLSL_FS_OPAQUE = `#version 300 es
precision highp float;
in vec3 v_pos;
in vec3 v_norm;
in vec4 v_color;
in float v_emissive;
uniform vec3 u_eye;
out vec4 outColor;

void main() {
  vec3 n = normalize(v_norm);
  vec3 v = normalize(u_eye - v_pos);
  vec3 l1 = normalize(vec3(0.45, 0.82, 0.35));
  vec3 l2 = normalize(vec3(-0.55, -0.30, -0.75));
  float diff = max(dot(n, l1), 0.0) * 0.68 + max(dot(n, l2), 0.0) * 0.24 + 0.22;
  float fresnel = pow(1.0 - max(dot(n, v), 0.0), 2.4);
  vec3 h = normalize(l1 + v);
  float spec = pow(max(dot(n, h), 0.0), 36.0) * 0.55;
  vec3 lit = v_color.rgb * (diff + v_emissive * 0.85) + v_color.rgb * fresnel * 0.95 + vec3(spec);
  outColor = vec4(lit, v_color.a);
}
`;

  const GLSL_FS_ADD = `#version 300 es
precision highp float;
in vec3 v_pos;
in vec3 v_norm;
in vec4 v_color;
in float v_emissive;
uniform vec3 u_eye;
out vec4 outColor;

void main() {
  vec3 n = normalize(v_norm);
  vec3 v = normalize(u_eye - v_pos);
  float core = 0.45 + 0.55 * max(dot(n, v), 0.0);
  vec3 rgb = v_color.rgb * (v_emissive * core) * v_color.a;
  outColor = vec4(rgb, v_color.a);
}
`;

  function initWebGL2(canvas) {
    const gl = canvas.getContext("webgl2", { antialias: true, alpha: false });
    if (!gl) return null;

    const compile = (type, src) => {
      const sh = gl.createShader(type);
      gl.shaderSource(sh, src);
      gl.compileShader(sh);
      if (!gl.getShaderParameter(sh, gl.COMPILE_STATUS)) {
        throw new Error(gl.getShaderInfoLog(sh) || "shader compile error");
      }
      return sh;
    };
    const link = (vsSrc, fsSrc) => {
      const p = gl.createProgram();
      gl.attachShader(p, compile(gl.VERTEX_SHADER, vsSrc));
      gl.attachShader(p, compile(gl.FRAGMENT_SHADER, fsSrc));
      gl.linkProgram(p);
      if (!gl.getProgramParameter(p, gl.LINK_STATUS)) {
        throw new Error(gl.getProgramInfoLog(p) || "program link error");
      }
      return p;
    };

    const progOpaque = link(GLSL_VS, GLSL_FS_OPAQUE);
    const progAdd = link(GLSL_VS, GLSL_FS_ADD);
    const stride = FLOATS_PER_VERT * 4;

    const makeVao = () => {
      const vao = gl.createVertexArray();
      const vbo = gl.createBuffer();
      gl.bindVertexArray(vao);
      gl.bindBuffer(gl.ARRAY_BUFFER, vbo);
      gl.bufferData(gl.ARRAY_BUFFER, MAX_VERTS * stride, gl.DYNAMIC_DRAW);
      gl.enableVertexAttribArray(0);
      gl.vertexAttribPointer(0, 3, gl.FLOAT, false, stride, 0);
      gl.enableVertexAttribArray(1);
      gl.vertexAttribPointer(1, 3, gl.FLOAT, false, stride, 12);
      gl.enableVertexAttribArray(2);
      gl.vertexAttribPointer(2, 4, gl.FLOAT, false, stride, 24);
      gl.enableVertexAttribArray(3);
      gl.vertexAttribPointer(3, 1, gl.FLOAT, false, stride, 40);
      gl.bindVertexArray(null);
      return { vao, vbo };
    };

    const opaqueBuf = makeVao();
    const addBuf = makeVao();

    return {
      name: "WebGL2 GLSL300",
      render(vpMat, eye) {
        gl.viewport(0, 0, canvas.width, canvas.height);
        gl.clearColor(0.012, 0.022, 0.055, 1.0);
        gl.depthMask(true);
        gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
        gl.enable(gl.DEPTH_TEST);
        gl.enable(gl.BLEND);

        if (opaqueBatch.count > 0) {
          gl.depthFunc(gl.LESS);
          gl.depthMask(true);
          gl.blendFunc(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA);
          gl.useProgram(progOpaque);
          gl.uniformMatrix4fv(gl.getUniformLocation(progOpaque, "u_viewProj"), false, vpMat);
          gl.uniform3fv(gl.getUniformLocation(progOpaque, "u_eye"), eye);
          gl.bindVertexArray(opaqueBuf.vao);
          gl.bindBuffer(gl.ARRAY_BUFFER, opaqueBuf.vbo);
          gl.bufferSubData(gl.ARRAY_BUFFER, 0, opaqueBatch.data.subarray(0, opaqueBatch.count * FLOATS_PER_VERT));
          gl.drawArrays(gl.TRIANGLES, 0, opaqueBatch.count);
        }

        if (additiveBatch.count > 0) {
          gl.depthFunc(gl.LEQUAL);
          gl.depthMask(false);
          gl.blendFunc(gl.ONE, gl.ONE);
          gl.useProgram(progAdd);
          gl.uniformMatrix4fv(gl.getUniformLocation(progAdd, "u_viewProj"), false, vpMat);
          gl.uniform3fv(gl.getUniformLocation(progAdd, "u_eye"), eye);
          gl.bindVertexArray(addBuf.vao);
          gl.bindBuffer(gl.ARRAY_BUFFER, addBuf.vbo);
          gl.bufferSubData(gl.ARRAY_BUFFER, 0, additiveBatch.data.subarray(0, additiveBatch.count * FLOATS_PER_VERT));
          gl.drawArrays(gl.TRIANGLES, 0, additiveBatch.count);
          gl.depthMask(true);
        }
        gl.bindVertexArray(null);
      },
    };
  }

  // =========================================================================
  // 3D Scene Geometry Assembly from `SceneSnapshot` + Smooth 60-120 FPS Time
  // =========================================================================
  function populateSceneBatches(scene, tSec) {
    opaqueBatch.reset();
    additiveBatch.reset();

    // Background 3D Cherenkov starfield
    for (const s of STARS) {
      additiveBatch.addSphere(s.pos[0], s.pos[1], s.pos[2], s.size, s.rgb, 0.45, 1.3);
    }
    if (!scene) return [];

    const pulse = Math.sin(tSec * 3.4) * 0.5 + 0.5;
    const deckCenters = new Map();

    // 1. Coaxial `BunchDeck3D` rings & octant stations
    for (const deck of scene.decks || []) {
      const c = [deck.center.x, deck.center.y, deck.center.z];
      deckCenters.set(deck.deck_id, c);
      const dimmed = state.spotlightDeckId && state.spotlightDeckId !== deck.deck_id;
      const alphaScale = dimmed ? 0.28 : 1.0;

      // Central injector core hub
      const hubCol = deck.completed ? [0.06, 0.72, 0.51] : [0.22, 0.74, 0.97];
      opaqueBatch.addSphere(c[0], c[1], c[2], 0.95, hubCol, 0.92 * alphaScale, 0.8);
      additiveBatch.addTorus(c[0], c[1], c[2], 2.2, 0.14, 24, 6, hubCol, 0.42 * alphaScale, 1.5);

      for (const rt of deck.rings || []) {
        let rgb = [0.20, 0.26, 0.36];
        let tubeR = 0.18;
        let emissive = 0.25;
        if (rt.active) {
          rgb = rt.ring === "lhc" ? [0.96, 0.62, 0.04] : [0.22, 0.74, 0.97];
          tubeR = 0.30;
          emissive = 1.1;
        } else if (rt.completed) {
          rgb = rt.ring === "lhc" ? [0.06, 0.73, 0.51] : [0.08, 0.56, 0.82];
          tubeR = 0.23;
          emissive = 0.65;
        }
        opaqueBatch.addTorus(c[0], c[1], c[2], rt.radius, tubeR, 52, 8, rgb, 0.88 * alphaScale, emissive);
        if (rt.active || rt.completed) {
          additiveBatch.addTorus(c[0], c[1], c[2], rt.radius, tubeR * 2.4, 44, 6, rgb, 0.22 * alphaScale, 1.4);
        }
      }

      for (const st of deck.stations || []) {
        const sp = [st.position.x, st.position.y, st.position.z];
        const sCol = (st.code === "P1" || st.code === "P5")
          ? [0.06, 0.73, 0.51]
          : (st.code === "P4" ? [0.96, 0.62, 0.04] : [0.32, 0.42, 0.56]);
        opaqueBatch.addSphere(sp[0], sp[1], sp[2], st.active ? 0.58 : 0.38, sCol, 0.9 * alphaScale, st.active ? 1.2 : 0.4);
      }
    }

    // 2. Grand outer `SuperLhcTorus`
    if (scene.super_lhc) {
      const sl = scene.super_lhc;
      const sc = [sl.center.x, sl.center.y, sl.center.z];
      const col = sl.extracted ? [0.06, 0.73, 0.51] : (sl.active ? [0.96, 0.62, 0.04] : [0.22, 0.30, 0.44]);
      opaqueBatch.addTorus(sc[0], sc[1], sc[2], sl.radius, 0.55, 76, 10, col, 0.92, sl.extracted || sl.active ? 0.95 : 0.3);
      additiveBatch.addTorus(sc[0], sc[1], sc[2], sl.radius, 1.45, 64, 8, col, sl.extracted || sl.active ? 0.28 : 0.10, 1.6);
      additiveBatch.addTorus(sc[0], sc[1], sc[2], sl.radius - 1.9, 0.18, 64, 6, [0.22, 0.74, 0.97], 0.35, 1.5);
    }

    // 3. Cubic 3D Bezier `TransferConduit3D` (`TT10` + `Super-LHC` feeders)
    for (let ci = 0; ci < (scene.conduits || []).length; ci++) {
      const cond = scene.conduits[ci];
      const cps = cond.control_points.map((p) => [p.x, p.y, p.z]);
      const col = cond.is_backtrack
        ? [0.96, 0.25, 0.37]
        : (cond.to_super_lhc ? [0.96, 0.62, 0.04] : [0.22, 0.74, 0.97]);
      const segs = 22;
      let prev = cps[0];
      const active = cond.active || cond.completed;
      for (let s = 1; s <= segs; s++) {
        const cur = evalBezier(cps[0], cps[1], cps[2], cps[3], s / segs);
        additiveBatch.addTubeSegment(prev, cur, 0.19, 0.19, 6, col, active ? 0.42 : 0.14, active ? 0.42 : 0.14, 1.45);
        prev = cur;
      }
      if (active) {
        const rawT = ((tSec * 0.68 + ci * 0.29) % 1.0 + 1.0) % 1.0;
        const pT = cond.is_backtrack ? 1.0 - rawT : rawT;
        const orb = evalBezier(cps[0], cps[1], cps[2], cps[3], pT);
        opaqueBatch.addSphere(orb[0], orb[1], orb[2], 0.46, [1.0, 1.0, 1.0], 0.98, 1.5);
        additiveBatch.addSphere(orb[0], orb[1], orb[2], 1.15, col, 0.42, 2.0);
      }
    }

    // 4. `P1` / `P5` `CollisionShockwave3D` Cherenkov bursts
    for (const sw of scene.shockwaves || []) {
      const sc = [sw.center.x, sw.center.y, sw.center.z];
      const col = sw.clean_annihilation ? [0.06, 0.78, 0.54] : [0.94, 0.27, 0.27];
      const gold = sw.clean_annihilation ? [0.98, 0.75, 0.14] : [0.96, 0.35, 0.25];
      const rOuter = 2.6 + 1.9 * pulse;
      additiveBatch.addTorus(sc[0], sc[1], sc[2], rOuter, 0.24, 32, 6, col, 0.48, 1.9);
      additiveBatch.addSphere(sc[0], sc[1], sc[2], 1.35 + 0.35 * pulse, gold, 0.45, 2.1);
      for (let k = 0; k < 8; k++) {
        const ang = (k * TAU) / 8.0 + tSec * 0.8;
        const tip = [sc[0] + Math.cos(ang) * 3.8, sc[1] + Math.sin(ang * 2.0) * 1.4, sc[2] + Math.sin(ang) * 3.8];
        additiveBatch.addTubeSegment(sc, tip, 0.18, 0.03, 5, gold, 0.55, 0.05, 1.9);
      }
    }

    // 5. `ParticleBody3D` live 60-120 FPS counter-rotating bodies, Stage-2 tethers, & wakes
    const baseSec = (scene.elapsed_ms || 0) / 1000.0;
    const dt = tSec - baseSec;
    const livePositions = new Map();
    const liveList = [];

    for (const p of scene.particles || []) {
      const dc = deckCenters.get(p.deck_id) || [0, 0, 0];
      const theta = p.theta_rad + p.omega_rad_per_sec * dt;
      const yPos = p.position.y;
      const pos = p.omega_rad_per_sec !== 0.0
        ? [dc[0] + p.orbit_radius * Math.cos(theta), yPos, dc[2] + p.orbit_radius * Math.sin(theta)]
        : [p.position.x, p.position.y, p.position.z];
      livePositions.set(p.id, pos);
      liveList.push({ p, pos, theta, dc });
    }

    for (const item of liveList) {
      const { p, pos, theta, dc } = item;
      const dimmed = state.spotlightDeckId && state.spotlightDeckId !== p.deck_id;
      const alpha = p.opacity * (dimmed ? 0.25 : 1.0);
      const isSel = state.selectedParticleId === p.id;
      const rCore = p.body_radius * (isSel ? 1.32 : 1.0);

      opaqueBatch.addSphere(pos[0], pos[1], pos[2], rCore, p.color_rgb, alpha, isSel ? 1.4 : 0.85);

      // Polarity halo & bloom
      const polRgb = p.polarity === "antimatter" ? [0.96, 0.45, 0.71] : (p.polarity === "matter" ? p.color_rgb : [0.85, 0.90, 0.96]);
      additiveBatch.addSphere(pos[0], pos[1], pos[2], rCore * 1.85, polRgb, 0.28 * alpha, 1.6);
      if (isSel) {
        additiveBatch.addTorus(pos[0], pos[1], pos[2], rCore * 2.3, 0.14, 24, 6, [0.98, 0.75, 0.14], 0.75, 2.0);
      }

      // Coulomb-barrier ignition lightning torus
      if (p.coulomb_flare) {
        additiveBatch.addTorus(pos[0], pos[1], pos[2], rCore * (2.1 + 0.9 * pulse), 0.16, 24, 6, [0.98, 0.75, 0.14], 0.65 * alpha, 2.2);
      }

      // Stage-2 fission provenance tether arc
      if (p.parent_id && livePositions.has(p.parent_id)) {
        const pa = livePositions.get(p.parent_id);
        const mid = [(pa[0] + pos[0]) * 0.5, Math.max(pa[1], pos[1]) + 2.2, (pa[2] + pos[2]) * 0.5];
        let prev = pa;
        for (let s = 1; s <= 8; s++) {
          const t = s / 8;
          const u = 1 - t;
          const cur = [
            u * u * pa[0] + 2 * u * t * mid[0] + t * t * pos[0],
            u * u * pa[1] + 2 * u * t * mid[1] + t * t * pos[1],
            u * u * pa[2] + 2 * u * t * mid[2] + t * t * pos[2],
          ];
          additiveBatch.addTubeSegment(prev, cur, 0.10, 0.10, 5, p.color_rgb, 0.36 * alpha, 0.36 * alpha, 1.5);
          prev = cur;
        }
      }

      // Sweeping curved orbital Cherenkov wake ribbon
      if (p.polarity !== "neutral" && !p.is_fissioned_anchor && !p.apoptosed) {
        const dir = p.polarity === "matter" ? 1.0 : -1.0;
        const span = Math.abs(p.omega_rad_per_sec) > 0.01 ? 0.55 : 0.25;
        let prev = pos;
        const steps = 8;
        for (let s = 1; s <= steps; s++) {
          const f0 = (s - 1) / steps;
          const f1 = s / steps;
          const th = theta + dir * span * f1;
          const cur = [dc[0] + p.orbit_radius * Math.cos(th), pos[1], dc[2] + p.orbit_radius * Math.sin(th)];
          additiveBatch.addTubeSegment(
            prev, cur,
            rCore * 0.52 * (1.0 - f0),
            rCore * 0.52 * (1.0 - f1),
            5,
            polRgb,
            0.48 * (1.0 - f0) * alpha,
            0.48 * (1.0 - f1) * alpha,
            1.7
          );
          prev = cur;
        }
      }
    }

    return liveList;
  }

  function evalBezier(p0, c1, c2, p3, t) {
    const u = 1.0 - t;
    const u2 = u * u, t2 = t * t;
    const b0 = u2 * u, b1 = 3 * u2 * t, b2 = 3 * u * t2, b3 = t2 * t;
    return [
      b0 * p0[0] + b1 * c1[0] + b2 * c2[0] + b3 * p3[0],
      b0 * p0[1] + b1 * c1[1] + b2 * c2[1] + b3 * p3[1],
      b0 * p0[2] + b1 * c1[2] + b2 * c2[2] + b3 * p3[2],
    ];
  }

  // =========================================================================
  // Camera Math (`[f32; 16]` Column-Major View-Projection + Screen Projection)
  // =========================================================================
  function computeCamera(cam, width, height) {
    const cp = Math.cos(cam.pitch), sp = Math.sin(cam.pitch);
    const cy = Math.cos(cam.yaw), sy = Math.sin(cam.yaw);
    const eye = [
      cam.target[0] + cam.distance * cp * sy,
      cam.target[1] + cam.distance * sp,
      cam.target[2] + cam.distance * cp * cy,
    ];
    const fwd = norm3([cam.target[0] - eye[0], cam.target[1] - eye[1], cam.target[2] - eye[2]]);
    let right = cross3(fwd, [0, 1, 0]);
    right = Math.hypot(right[0], right[1], right[2]) < 1e-5 ? [1, 0, 0] : norm3(right);
    const up = norm3(cross3(right, fwd));
    const back = [-fwd[0], -fwd[1], -fwd[2]];

    const view = new Float32Array([
      right[0], up[0], back[0], 0,
      right[1], up[1], back[1], 0,
      right[2], up[2], back[2], 0,
      -dot3(right, eye), -dot3(up, eye), -dot3(back, eye), 1,
    ]);

    const aspect = Math.max(width, 1) / Math.max(height, 1);
    const f = 1.0 / Math.tan(0.5 * cam.fovY);
    const near = 1.0, far = 650.0, nf = 1.0 / (near - far);
    const proj = new Float32Array([
      f / aspect, 0, 0, 0,
      0, f, 0, 0,
      0, 0, (far + near) * nf, -1,
      0, 0, 2 * far * near * nf, 0,
    ]);

    return { eye, right, up, fwd, vp: mulMat4(proj, view) };
  }

  function projectToScreen(world, camBasis, cssW, cssH, fovY) {
    const rx = world[0] - camBasis.eye[0];
    const ry = world[1] - camBasis.eye[1];
    const rz = world[2] - camBasis.eye[2];
    const depth = rx * camBasis.fwd[0] + ry * camBasis.fwd[1] + rz * camBasis.fwd[2];
    if (depth <= 0.4) return null;
    const cx = rx * camBasis.right[0] + ry * camBasis.right[1] + rz * camBasis.right[2];
    const cy = rx * camBasis.up[0] + ry * camBasis.up[1] + rz * camBasis.up[2];
    const focal = (0.5 * cssH) / Math.tan(0.5 * fovY);
    const scale = focal / depth;
    return { x: 0.5 * cssW + cx * scale, y: 0.5 * cssH - cy * scale, depth, scale };
  }

  function mulMat4(a, b) {
    const o = new Float32Array(16);
    for (let col = 0; col < 4; col++) {
      for (let row = 0; row < 4; row++) {
        o[col * 4 + row] =
          a[0 * 4 + row] * b[col * 4 + 0] +
          a[1 * 4 + row] * b[col * 4 + 1] +
          a[2 * 4 + row] * b[col * 4 + 2] +
          a[3 * 4 + row] * b[col * 4 + 3];
      }
    }
    return o;
  }

  function dot3(a, b) { return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]; }
  function cross3(a, b) {
    return [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
  }
  function norm3(v) {
    const l = Math.hypot(v[0], v[1], v[2]) || 1.0;
    return [v[0] / l, v[1] / l, v[2] / l];
  }

  // =========================================================================
  // REST & Live SSE Telemetry Wiring
  // =========================================================================
  function apiHeaders() {
    return authToken ? { Authorization: `Bearer ${authToken}` } : {};
  }

  function withTokenUrl(path) {
    if (!authToken) return path;
    const sep = path.includes("?") ? "&" : "?";
    return `${path}${sep}token=${encodeURIComponent(authToken)}`;
  }

  async function fetchRuns() {
    const res = await fetch("/api/runs", { headers: apiHeaders() });
    if (!res.ok) return;
    const payload = await res.json();
    state.runs = (payload.leaderboard && payload.leaderboard.rows) || [];
    const sel = document.getElementById("run-select");
    sel.innerHTML = "";
    for (const row of state.runs) {
      if (!row.run_id) continue;
      const opt = document.createElement("option");
      opt.value = row.run_id;
      const mark = row.extracted ? "★" : "•";
      const rxn = row.reaction || "triple_alpha";
      opt.textContent = `#${row.rank} ${mark} ${row.run_id.slice(0, 8)} · ${rxn} · E=${row.mean_active_composite.toFixed(3)}`;
      sel.appendChild(opt);
    }
    if (state.currentRunId === "latest" && payload.default_run_id) {
      state.currentRunId = payload.default_run_id;
    }
    if (state.currentRunId && sel.querySelector(`option[value="${state.currentRunId}"]`)) {
      sel.value = state.currentRunId;
    }
  }

  async function fetchSnapshot(autoFrame = false) {
    const q = new URLSearchParams();
    if (state.appliedSeq !== null) q.set("seq", String(state.appliedSeq));
    const qs = q.toString();
    const url = `/api/runs/${encodeURIComponent(state.currentRunId)}/snapshot${qs ? "?" + qs : ""}`;
    const res = await fetch(url, { headers: apiHeaders() });
    if (!res.ok) return;
    const data = await res.json();
    state.scene = data.scene;
    state.hud = data.hud;
    state.maxSeq = Math.max(1, data.max_seq || 1);
    if (autoFrame) applyAutoFrame(data.scene);
    syncHudDom();
  }

  function applyAutoFrame(scene) {
    if (!scene) return;
    let minY = 0, maxY = 0, maxH = 26;
    for (const d of scene.decks || []) {
      minY = Math.min(minY, d.center.y);
      maxY = Math.max(maxY, d.center.y);
      maxH = Math.max(maxH, Math.hypot(d.center.x, d.center.z) + d.outer_radius + 4);
    }
    if (scene.super_lhc) {
      minY = Math.min(minY, scene.super_lhc.center.y);
      maxH = Math.max(maxH, scene.super_lhc.radius + 6);
    }
    const midY = 0.5 * (minY + maxY) - 1.0;
    state.camera.goalTarget = [0, midY, 0];
    state.camera.goalYaw = -0.62;
    state.camera.goalPitch = (scene.decks || []).length > 1 ? 0.50 : 0.58;
    state.camera.goalDistance = Math.min(175, Math.max(66, maxH * 2.15 + Math.abs(maxY - minY) * 1.1));
  }

  function connectLiveSse() {
    disconnectSse();
    if (!state.liveSse || !state.currentRunId) return;
    const since = state.scene ? state.scene.last_seq : 0;
    const url = withTokenUrl(`/api/runs/${encodeURIComponent(state.currentRunId)}/events?since_seq=${since}`);
    const es = new EventSource(url);
    state.sseSource = es;
    es.addEventListener("envelope", () => {
      if (!state.liveSse) return;
      if (state.sseReloadTimer) return;
      state.sseReloadTimer = setTimeout(async () => {
        state.sseReloadTimer = null;
        state.appliedSeq = null;
        await fetchSnapshot(false);
      }, 90);
    });
    es.onerror = () => {
      es.close();
      if (state.sseSource === es) state.sseSource = null;
    };
  }

  function disconnectSse() {
    if (state.sseSource) {
      state.sseSource.close();
      state.sseSource = null;
    }
  }

  // =========================================================================
  // HUD DOM & Interactive Controls
  // =========================================================================
  function syncHudDom() {
    const sc = state.scene;
    if (!sc) return;

    document.getElementById("task-subtitle").textContent = sc.task || "";
    const phaseEl = document.getElementById("phase-badge");
    phaseEl.textContent = (sc.phase || "waiting").toUpperCase().replace("_", " ");
    phaseEl.style.color = sc.phase === "extracted" ? "#10b981" : (sc.phase === "beam_dumped" ? "#ef4444" : "#38bdf8");

    document.getElementById("m-reaction").textContent = sc.reaction || "triple_alpha";
    document.getElementById("m-ring").textContent = (sc.current_ring || "linac").toUpperCase();
    document.getElementById("m-seq").textContent = `#${sc.last_seq}`;
    document.getElementById("m-orbits").textContent = String(sc.total_orbits);
    document.getElementById("m-tokens").textContent = sc.total_tokens.toLocaleString();
    document.getElementById("m-ecomp").textContent = sc.mean_active_composite.toFixed(3);
    document.getElementById("m-s3").textContent = `${sc.s3_permits}/${sc.s3_max_permits} (${sc.s3_ema_failure.toFixed(2)})`;

    const slider = document.getElementById("seq-slider");
    slider.max = String(state.maxSeq);
    slider.value = String(sc.last_seq || 1);
    document.getElementById("scrubber-label").textContent = `seq #${sc.last_seq} / #${state.maxSeq}`;

    const runParam = encodeURIComponent(state.currentRunId);
    const seqQs = state.appliedSeq !== null ? `?seq=${state.appliedSeq}` : "";
    document.getElementById("btn-export-svg").href = withTokenUrl(`/api/runs/${runParam}/frame.svg${seqQs}`);
    document.getElementById("btn-export-png").href = withTokenUrl(`/api/runs/${runParam}/frame.png${seqQs}`);

    // Decks list
    const deckList = document.getElementById("deck-list");
    deckList.innerHTML = "";
    const allBtn = document.createElement("button");
    allBtn.className = "deck-btn" + (state.spotlightDeckId === null ? " active" : "");
    allBtn.textContent = `ALL DECKS (${sc.decks.length})`;
    allBtn.onclick = () => {
      state.spotlightDeckId = null;
      applyAutoFrame(sc);
      syncHudDom();
    };
    deckList.appendChild(allBtn);

    for (const d of sc.decks) {
      const btn = document.createElement("button");
      btn.className = "deck-btn" + (state.spotlightDeckId === d.deck_id ? " active" : "");
      const mark = d.completed ? "✓" : "●";
      const bm25 = d.bm25_score ? ` · ${d.bm25_score.toFixed(1)}` : "";
      btn.textContent = `${mark} WF${d.wavefront_idx} ${d.package_name} [${d.target_kind}]${bm25}`;
      btn.onclick = () => {
        state.spotlightDeckId = d.deck_id;
        state.camera.goalTarget = [d.center.x, d.center.y, d.center.z];
        state.camera.goalDistance = 56.0;
        syncHudDom();
      };
      deckList.appendChild(btn);
    }

    // Particle chips & Inspector
    document.getElementById("particle-count-lbl").textContent = `(${sc.particles.length})`;
    const chips = document.getElementById("particle-chips");
    chips.innerHTML = "";
    for (const p of sc.particles) {
      const chip = document.createElement("button");
      chip.className = "p-chip" + (state.selectedParticleId === p.id ? " selected" : "");
      const g = p.polarity === "matter" ? "↻" : (p.polarity === "antimatter" ? "↺" : "○");
      chip.textContent = `${g} ${p.element_symbol} ${p.module_name}`;
      chip.style.borderLeft = `3px solid ${p.color_hex}`;
      chip.onclick = () => {
        state.selectedParticleId = p.id;
        renderInspector();
        syncHudDom();
      };
      chips.appendChild(chip);
    }
    renderInspector();

    // Live feed tail
    const feedEl = document.getElementById("feed-list");
    feedEl.innerHTML = "";
    const feedItems = (state.hud && state.hud.feed) ? state.hud.feed.slice(-18).reverse() : [];
    for (const f of feedItems) {
      const row = document.createElement("div");
      row.className = "feed-item" + (f.ok ? "" : " fail");
      row.textContent = `#${f.seq} [${(f.kind || "").toUpperCase()}] ${f.summary}`;
      feedEl.appendChild(row);
    }
  }

  function renderInspector() {
    const card = document.getElementById("inspector-card");
    const sc = state.scene;
    if (!sc || !state.selectedParticleId) return;
    const p = sc.particles.find((x) => x.id === state.selectedParticleId);
    if (!p) return;

    const mkBar = (lbl, val, col) =>
      `<div class="bar-row"><span class="bar-lbl">${lbl}</span><div class="bar-track"><div class="bar-fill" style="width:${Math.round(val * 100)}%;background:${col}"></div></div><span>${val.toFixed(2)}</span></div>`;

    const paths = (p.owned_paths || []).join(", ") || "—";
    const diag = p.last_diagnostic ? `<div style="margin-top:5px;color:#fbbf24">Diag: ${escapeHtml(p.last_diagnostic)}</div>` : "";
    const coulomb = p.coulomb_flare ? " · ⚡ COULOMB IGNITED" : "";
    const fiss = p.is_fissioned_anchor ? " · FISSION ANCHOR" : (p.parent_id ? " · STAGE-2 EPICYCLE" : "");

    card.innerHTML = `
      <div style="font-weight:700;color:${p.color_hex}">${escapeHtml(p.module_name)} <span class="muted">(${escapeHtml(p.deck_id)})</span></div>
      <div class="muted" style="font-size:10px;margin-bottom:4px">${p.polarity.toUpperCase()} · ${p.element_symbol}${coulomb}${fiss} · ${p.ring.toUpperCase()} · orb:${p.orbit} · ${p.loc} LOC</div>
      ${mkBar("E_CMP", p.composite, "#10b981")}
      ${mkBar("KIN", p.kinetic, "#38bdf8")}
      ${mkBar("FOC", p.focus, "#60a5fa")}
      ${mkBar("LUM", p.luminosity, "#f59e0b")}
      ${mkBar("COH", p.coherence, "#a855f7")}
      <div class="muted" style="margin-top:5px;font-size:10px">Morphogens: mass=${p.mass.toFixed(2)} · churn=${p.churn.toFixed(2)} · infl=${p.inflammation.toFixed(2)}</div>
      <div class="muted" style="margin-top:3px;font-size:9.5px;word-break:break-all">Owned: ${escapeHtml(paths)}</div>
      ${diag}
    `;
  }

  function escapeHtml(s) {
    return String(s).replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
  }

  // =========================================================================
  // Floating 3D HTML Labels & Mouse Interaction
  // =========================================================================
  function updateLabelsOverlay(liveParticles, camBasis, cssW, cssH) {
    const layer = document.getElementById("labels-layer");
    const sc = state.scene;
    if (!sc) { layer.innerHTML = ""; return; }

    let html = "";
    state.projectedParticles = [];

    for (const d of sc.decks || []) {
      const pr = projectToScreen([d.center.x, d.center.y + 2.6, d.center.z], camBasis, cssW, cssH, state.camera.fovY);
      if (pr && pr.x > 20 && pr.x < cssW - 20 && pr.y > 60 && pr.y < cssH - 50) {
        html += `<div class="label-3d deck-tag" style="left:${pr.x.toFixed(1)}px;top:${pr.y.toFixed(1)}px">WF${d.wavefront_idx} · ${escapeHtml(d.package_name)}</div>`;
      }
    }

    for (const item of liveParticles) {
      const pr = projectToScreen(item.pos, camBasis, cssW, cssH, state.camera.fovY);
      if (!pr) continue;
      const hitR = Math.max(12, item.p.body_radius * pr.scale * 0.14);
      state.projectedParticles.push({ id: item.p.id, x: pr.x, y: pr.y, r: hitR, depth: pr.depth });
      if (pr.x > 30 && pr.x < cssW - 30 && pr.y > 68 && pr.y < cssH - 55 && !item.p.apoptosed) {
        const g = item.p.polarity === "matter" ? "↻" : (item.p.polarity === "antimatter" ? "↺" : "○");
        const bolt = item.p.coulomb_flare ? "⚡" : "";
        html += `<div class="label-3d" style="left:${pr.x.toFixed(1)}px;top:${(pr.y - 10).toFixed(1)}px;border-color:${item.p.color_hex}66">${g} ${item.p.element_symbol}${bolt} ${escapeHtml(item.p.module_name.slice(0, 14))}</div>`;
      }
    }
    layer.innerHTML = html;
  }

  function wireControls(canvas) {
    let dragging = false, panMode = false, downX = 0, downY = 0, moved = false;

    canvas.addEventListener("pointerdown", (e) => {
      dragging = true;
      panMode = e.button === 2 || e.shiftKey;
      downX = e.clientX; downY = e.clientY;
      moved = false;
      canvas.setPointerCapture(e.pointerId);
    });
    canvas.addEventListener("contextmenu", (e) => e.preventDefault());

    canvas.addEventListener("pointermove", (e) => {
      if (!dragging) return;
      const dx = e.clientX - downX;
      const dy = e.clientY - downY;
      if (Math.hypot(dx, dy) > 3) moved = true;
      downX = e.clientX; downY = e.clientY;

      state.camera.goalYaw = null;
      state.camera.goalPitch = null;
      if (panMode) {
        const scale = state.camera.distance * 0.0016;
        state.camera.target[0] -= dx * scale * Math.cos(state.camera.yaw);
        state.camera.target[2] += dx * scale * Math.sin(state.camera.yaw);
        state.camera.target[1] += dy * scale;
        state.camera.goalTarget = [...state.camera.target];
      } else {
        state.camera.yaw -= dx * 0.0065;
        state.camera.pitch = Math.max(-1.38, Math.min(1.38, state.camera.pitch + dy * 0.0065));
      }
    });

    canvas.addEventListener("pointerup", (e) => {
      dragging = false;
      if (!moved) {
        // 3D screen-projected ray hit test on nearest particle sphere
        let best = null;
        for (const cand of state.projectedParticles) {
          const dist = Math.hypot(e.clientX - cand.x, e.clientY - cand.y);
          if (dist <= cand.r && (!best || cand.depth < best.depth)) {
            best = cand;
          }
        }
        if (best) {
          state.selectedParticleId = best.id;
          renderInspector();
          syncHudDom();
        }
      }
    });

    canvas.addEventListener("wheel", (e) => {
      e.preventDefault();
      state.camera.goalDistance = null;
      state.camera.distance = Math.max(18, Math.min(260, state.camera.distance * (1 + e.deltaY * 0.001)));
    }, { passive: false });

    document.getElementById("run-select").onchange = async (e) => {
      state.currentRunId = e.target.value;
      state.appliedSeq = null;
      state.selectedParticleId = null;
      state.spotlightDeckId = null;
      await fetchSnapshot(true);
      connectLiveSse();
    };

    document.getElementById("btn-cam-auto").onclick = () => applyAutoFrame(state.scene);
    document.getElementById("btn-cam-top").onclick = () => {
      state.camera.goalYaw = 0.0;
      state.camera.goalPitch = 1.34;
    };
    document.getElementById("btn-cam-side").onclick = () => {
      state.camera.goalYaw = 0.0;
      state.camera.goalPitch = 0.14;
    };

    const playBtn = document.getElementById("btn-play");
    playBtn.onclick = () => {
      state.playing = !state.playing;
      playBtn.textContent = state.playing ? "⏸" : "▶";
    };

    const stepSeq = async (delta) => {
      state.liveSse = false;
      document.getElementById("btn-live-sse").classList.remove("live-active");
      disconnectSse();
      const cur = state.appliedSeq !== null ? state.appliedSeq : (state.scene ? state.scene.last_seq : 1);
      state.appliedSeq = Math.max(1, Math.min(state.maxSeq, cur + delta));
      await fetchSnapshot(false);
    };
    document.getElementById("btn-prev-seq").onclick = () => stepSeq(-1);
    document.getElementById("btn-next-seq").onclick = () => stepSeq(1);

    document.getElementById("seq-slider").oninput = async (e) => {
      state.liveSse = false;
      document.getElementById("btn-live-sse").classList.remove("live-active");
      disconnectSse();
      state.appliedSeq = Number(e.target.value);
      await fetchSnapshot(false);
    };

    document.getElementById("speed-select").onchange = (e) => {
      state.speed = Number(e.target.value) || 1.0;
    };

    const liveBtn = document.getElementById("btn-live-sse");
    liveBtn.onclick = async () => {
      state.liveSse = !state.liveSse;
      liveBtn.classList.toggle("live-active", state.liveSse);
      if (state.liveSse) {
        state.appliedSeq = null;
        await fetchSnapshot(false);
        connectLiveSse();
      } else {
        disconnectSse();
      }
    };

    window.addEventListener("keydown", (e) => {
      if (e.code === "Space") { e.preventDefault(); playBtn.click(); }
      else if (e.key === "[") stepSeq(-1);
      else if (e.key === "]") stepSeq(1);
      else if (e.key === "r" || e.key === "R") applyAutoFrame(state.scene);
    });
  }

  // =========================================================================
  // Boot & Main Render Loop
  // =========================================================================
  async function boot() {
    const canvas = document.getElementById("collider-canvas");
    let gpu = await initWebGPU(canvas);
    if (!gpu) gpu = initWebGL2(canvas);

    const gpuBadge = document.getElementById("gpu-badge");
    if (gpu) {
      state.gpuBackend = gpu.name;
      gpuBadge.textContent = `GPU: ${gpu.name}`;
    } else {
      gpuBadge.textContent = "GPU: SVG FALLBACK";
    }

    wireControls(canvas);
    await fetchRuns();
    await fetchSnapshot(true);
    connectLiveSse();

    function frame(nowMs) {
      const dt = Math.min(0.1, (nowMs - state.lastFrameMs) / 1000.0);
      state.lastFrameMs = nowMs;
      if (state.playing) state.simTimeSec += dt * state.speed;

      // Smooth damped camera glide
      const cam = state.camera;
      for (let i = 0; i < 3; i++) cam.target[i] += (cam.goalTarget[i] - cam.target[i]) * Math.min(1, dt * 8.0);
      if (cam.goalYaw !== null) {
        cam.yaw += (cam.goalYaw - cam.yaw) * Math.min(1, dt * 7.0);
        if (Math.abs(cam.goalYaw - cam.yaw) < 0.002) cam.goalYaw = null;
      }
      if (cam.goalPitch !== null) {
        cam.pitch += (cam.goalPitch - cam.pitch) * Math.min(1, dt * 7.0);
        if (Math.abs(cam.goalPitch - cam.pitch) < 0.002) cam.goalPitch = null;
      }
      if (cam.goalDistance !== null) {
        cam.distance += (cam.goalDistance - cam.distance) * Math.min(1, dt * 7.0);
        if (Math.abs(cam.goalDistance - cam.distance) < 0.05) cam.goalDistance = null;
      }

      const dpr = Math.min(window.devicePixelRatio || 1, 2);
      const cssW = window.innerWidth, cssH = window.innerHeight;
      const pxW = Math.floor(cssW * dpr), pxH = Math.floor(cssH * dpr);
      if (canvas.width !== pxW || canvas.height !== pxH) {
        canvas.width = pxW; canvas.height = pxH;
      }

      const camBasis = computeCamera(cam, pxW, pxH);
      const liveParticles = populateSceneBatches(state.scene, state.simTimeSec);
      if (gpu) gpu.render(camBasis.vp, camBasis.eye, state.simTimeSec);
      updateLabelsOverlay(liveParticles, camBasis, cssW, cssH);

      requestAnimationFrame(frame);
    }
    requestAnimationFrame(frame);
  }

  boot();
})();
