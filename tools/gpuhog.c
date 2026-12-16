// GPU hog: vẽ liên tục một shader nặng vào FBO ngoài màn hình (EGL surfaceless), như app vẽ nặng
// hay LLM chạy trên GPU. gpuhog SỐ_VÒNG GIÂY [CỠ]: mỗi lệnh vẽ một quad CỠ×CỠ, mỗi điểm ảnh lặp SỐ_VÒNG lần.
#include <EGL/egl.h>
#include <EGL/eglext.h>
#include <GLES3/gl3.h>
#include <stdio.h>
#include <stdlib.h>
#include <time.h>
static double now(void){struct timespec t;clock_gettime(CLOCK_MONOTONIC,&t);return t.tv_sec+t.tv_nsec/1e9;}
static GLuint sh(GLenum k,const char*s){GLuint o=glCreateShader(k);glShaderSource(o,1,&s,0);glCompileShader(o);GLint ok;glGetShaderiv(o,GL_COMPILE_STATUS,&ok);if(!ok){char b[1000];glGetShaderInfoLog(o,1000,0,b);fprintf(stderr,"%s\n",b);exit(1);}return o;}
int main(int argc,char**argv){
  int iters=argc>1?atoi(argv[1]):2000; double secs=argc>2?atof(argv[2]):20; int size=argc>3?atoi(argv[3]):1024;
  PFNEGLGETPLATFORMDISPLAYEXTPROC gpd=(void*)eglGetProcAddress("eglGetPlatformDisplayEXT");
  EGLDisplay d=gpd(EGL_PLATFORM_SURFACELESS_MESA,EGL_DEFAULT_DISPLAY,0);
  if(!eglInitialize(d,0,0)){fprintf(stderr,"egl init\n");return 1;}
  eglBindAPI(EGL_OPENGL_ES_API);
  EGLint ca[]={EGL_CONTEXT_MAJOR_VERSION,3,EGL_NONE};
  EGLContext c=eglCreateContext(d,EGL_NO_CONFIG_KHR,EGL_NO_CONTEXT,ca);
  if(!c||!eglMakeCurrent(d,EGL_NO_SURFACE,EGL_NO_SURFACE,c)){fprintf(stderr,"ctx\n");return 1;}
  GLuint tex,fbo;glGenTextures(1,&tex);glBindTexture(GL_TEXTURE_2D,tex);glTexStorage2D(GL_TEXTURE_2D,1,GL_RGBA8,size,size);
  glGenFramebuffers(1,&fbo);glBindFramebuffer(GL_FRAMEBUFFER,fbo);glFramebufferTexture2D(GL_FRAMEBUFFER,GL_COLOR_ATTACHMENT0,GL_TEXTURE_2D,tex,0);
  const char*vs="#version 300 es\nvoid main(){vec2 p=vec2(gl_VertexID&1,gl_VertexID>>1)*4.0-1.0;gl_Position=vec4(p,0,1);}";
  char fs[1024];snprintf(fs,sizeof fs,"#version 300 es\nprecision highp float;uniform float t;out vec4 o;void main(){vec2 p=gl_FragCoord.xy*0.001+t;float a=0.0;for(int i=0;i<%d;i++){a+=sin(p.x+float(i)*0.01)*cos(p.y-a*0.5);}o=vec4(a,a*0.5,0,1);}",iters);
  GLuint pr=glCreateProgram();glAttachShader(pr,sh(GL_VERTEX_SHADER,vs));glAttachShader(pr,sh(GL_FRAGMENT_SHADER,fs));glLinkProgram(pr);glUseProgram(pr);
  GLint ut=glGetUniformLocation(pr,"t");glViewport(0,0,size,size);
  double t0=now(),last=t0;int n=0;double worst=0;
  while(now()-t0<secs){double a=now();glUniform1f(ut,(float)a);glDrawArrays(GL_TRIANGLES,0,3);glFinish();double dt=now()-a;if(dt>worst)worst=dt;n++;
    if(now()-last>5){printf("gpuhog: %d lệnh vẽ, trung bình %.1f ms, lâu nhất %.1f ms\n",n,(now()-t0)/n*1000,worst*1000);fflush(stdout);last=now();}}
  printf("gpuhog xong: %d lệnh vẽ trong %.0f s, trung bình %.1f ms, lâu nhất %.1f ms\n",n,secs,(now()-t0)/n*1000,worst*1000);
  return 0;}
