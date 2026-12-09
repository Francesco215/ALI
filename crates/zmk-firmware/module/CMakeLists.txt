if(CONFIG_KEYMAP_STUDIO_USB_RESTART)
  zephyr_library()
  zephyr_library_sources(src/usb_restart.c)
endif()
