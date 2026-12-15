// SPDX-License-Identifier: GPL-3.0-or-later
//
// LiMac (rama Metal): la pantalla del host en Linux.
//
// En iDroid (gpu/host/display_out.hpp) esta clase entrega cada cuadro a la app de Android como el
// AHardwareBuffer en que la GPU lo dibujó, sin copias. En Linux, LiMac ya muestra las superficies
// del framebuffer por su propio camino (tahoe-view / el framebuffer de tahoe-run), así que aquí la
// pantalla del host no existe todavía: `start` siempre devuelve false, el host arranca sin
// `--display` y kPresent responde kIOReturnUnsupported. Con eso tahoe-run muestra las páginas de la
// superficie él mismo, que es lo que gpu_link.h prevé para cuando "nada toma las imágenes del host".
//
// Pendiente (siguiente etapa del experimento): una ventana Vulkan propia (Wayland/X11) o exportar la
// imagen como dma-buf para tahoe-view, que sería el equivalente del "sin copias" de iDroid.
#pragma once

#include <stdint.h>

#include <string>

class DisplayOut {
 public:
  explicit DisplayOut(void (*say)(const char* fmt, ...)) : say_(say) {}

  bool start(uint32_t, uint32_t, const std::string&) {
    if (say_) say_("display: en Linux el host aún no muestra cuadros; tahoe-run los muestra");
    return false;
  }
  uint32_t width() const { return 0; }
  uint32_t height() const { return 0; }
  void* window() const { return nullptr; }
  bool showing() { return false; }
  void note_presented() {}
  void hide() {}

 private:
  void (*say_)(const char* fmt, ...);
};
