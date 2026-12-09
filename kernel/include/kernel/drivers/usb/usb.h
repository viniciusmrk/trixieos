#ifndef TRIXIEOS_USB_H
#define TRIXIEOS_USB_H

#include <stdint.h>

typedef struct usb_device {
    uint8_t addr;
    uint8_t speed;
    uint8_t port;
    uint8_t slot;
    uint16_t max_packet;
    struct usb_device *next;
} usb_device_t;

void usb_init(void);
void usb_set_enabled(int en);
int usb_is_enabled(void);
void usb_kbd_set_enabled(int en);
int usb_xhci_present(void);
int usb_ehci_present(void);
int usb_uhci_present(void);
int usb_xhci_ports(void);
int usb_ehci_ports(void);
int usb_xhci_ready(void);
int usb_xhci_connected(void);
void usb_poll(void);
void usb_auto_detect(void);
int usb_hid_ready(void);
int usb_mouse_ready(void);
int usb_mouse_x(void);
int usb_mouse_y(void);
int usb_mouse_btn(void);
void usb_mouse_get_delta(int *dx,int *dy);
uint32_t usb_mouse_report_count(void);
void usb_service_start(void);

#endif
