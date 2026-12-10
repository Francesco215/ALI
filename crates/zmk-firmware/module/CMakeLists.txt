if(CONFIG_KEYMAP_STUDIO_USB_RESTART)
  zephyr_library()
  zephyr_library_sources(src/usb_restart.c)
endif()

if(CONFIG_ZMK_STUDIO_RPC AND ALI_STUDIO_ACTIVE_LAYER)
  target_sources(app PRIVATE src/active_layer.c)
endif()
