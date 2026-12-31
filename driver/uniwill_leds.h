/* SPDX-License-Identifier: GPL-2.0+ */
/*!
 * Copyright (c) 2018-2020 TUXEDO Computers GmbH <tux@tuxedocomputers.com>
 *
 * This file is part of tuxedo-drivers.
 *
 * This program is free software; you can redistribute it and/or modify
 * it under the terms of the GNU General Public License as published by
 * the Free Software Foundation; either version 2 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
 * GNU General Public License for more details.
 *
 * You should have received a copy of the GNU General Public License along
 * with this program; if not, see <https://www.gnu.org/licenses/>.
 */

#ifndef UNIWILL_LEDS_H
#define UNIWILL_LEDS_H

#include <linux/platform_device.h>
#include <linux/version.h>

typedef enum {
	UNIWILL_KB_BACKLIGHT_TYPE_NONE,
	UNIWILL_KB_BACKLIGHT_TYPE_FIXED_COLOR,
	UNIWILL_KB_BACKLIGHT_TYPE_FIXED_COLOR_5_LEVELS,
	UNIWILL_KB_BACKLIGHT_TYPE_1_ZONE_RGB,
	UNIWILL_KB_BACKLIGHT_TYPE_PER_KEY_RGB
} clevo_cc_uniwill_kb_backlight_type_t;

int clevo_cc_uniwill_leds_init(struct platform_device *dev);
int clevo_cc_uniwill_leds_remove(struct platform_device *dev);

clevo_cc_uniwill_kb_backlight_type_t clevo_cc_uniwill_leds_get_backlight_type_extern(void);
void clevo_cc_uniwill_leds_restore_state_extern(void);
bool clevo_cc_uniwill_leds_notify_brightness_change_extern(void);

// TODO The following should go into a seperate .c file, but for this to work more reworking is required in the tuxedo_keyboard structure.

//#include "uniwill_leds.h"

#include <linux/types.h>
#include <linux/leds.h>
#include <linux/led-class-multicolor.h>
#include "uniwill_interfaces.h"

#define UNIWILL_KBD_BRIGHTNESS_MAX_WHITE		0x02
#define UNIWILL_KBD_BRIGHTNESS_DEFAULT_WHITE		0x00

#define UNIWILL_KBD_BRIGHTNESS_MAX_WHITE_5		0x04

#define UNIWILL_KBD_BRIGHTNESS_MAX_1_ZONE_RGB		0x04
#define UNIWILL_KBD_BRIGHTNESS_DEFAULT_1_ZONE_RGB	0x00

#define UNIWILL_KBD_INTENSITY_MAX_1_ZONE_RGB		0xff
#define UNIWILL_KBD_COLOR_DEFAULT_RED			0xff
#define UNIWILL_KBD_COLOR_DEFAULT_GREEN			0xff
#define UNIWILL_KBD_COLOR_DEFAULT_BLUE			0xff

static clevo_cc_uniwill_kb_backlight_type_t clevo_cc_uniwill_kb_backlight_type = UNIWILL_KB_BACKLIGHT_TYPE_NONE;
static u8 clevo_cc_uniwill_barebone_id = 0;
static bool clevo_cc_uniwill_kbl_brightness_ec_controlled = false;
static bool uw_leds_initialized = false;

static int clevo_cc_uniwill_write_kbd_bl_brightness(u8 brightness)
{
	int result = 0;
	u8 data = 0;

	result = clevo_cc_uniwill_read_ec_ram(UW_EC_REG_KBD_BL_STATUS, &data);
	if (result)
		return result;
	data &= 0x0f; // lower bits must be preserved
	data |= brightness << 5; // upper 2 to 3 bits encode brightness
	data |= UW_EC_REG_KBD_BL_STATUS_SUBCMD_RESET; // "apply bit"
	return clevo_cc_uniwill_write_ec_ram(UW_EC_REG_KBD_BL_STATUS, data);
}

static int clevo_cc_uniwill_write_kbd_bl_brightness_white_workaround(u8 brightness)
{
	int result = 0;
	u8 data = 0;

	// When keyboard backlight is off, new settings to 0x078c do not get applied automatically
	// on Pulse Gen1/2 until next keypress or manual change to the 0x1808 immediate brightness
	// value for some reason.
	// Sidenote: IBP Gen6/7 has immediate brightness value on 0x1802 and not on 0x1808, but does
	// not need this workaround. No model check required because this doesn't do anything on
	// these devices.

	result = clevo_cc_uniwill_read_ec_ram(UW_EC_REG_KBD_BL_RGB_BLUE_BRIGHTNESS_IMMEDIATE, &data);
	if (result)
		pr_debug("clevo_cc_uniwill_write_kbd_bl_white(): Get UW_EC_REG_KBD_BL_RGB_BLUE_BRIGHTNESS_IMMEDIATE failed.\n");

	if (!data && brightness) {
		result = clevo_cc_uniwill_write_ec_ram(UW_EC_REG_KBD_BL_RGB_BLUE_BRIGHTNESS_IMMEDIATE, 0x01);
		if (result)
			pr_debug("clevo_cc_uniwill_write_kbd_bl_white(): Set UW_EC_REG_KBD_BL_RGB_BLUE_BRIGHTNESS_IMMEDIATE failed.\n");
	}

	return clevo_cc_uniwill_write_kbd_bl_brightness(brightness);
}

// Converts the range 0-255 to the range 0-50
static int tf_convert_rgb_range(u8 input) {
	return input*200/(255*4);
}

static int clevo_cc_uniwill_write_kbd_bl_color(u8 red, u8 green, u8 blue)
{
	int result = 0;
	u8 data = 0;

	// If, after conversion, all three (red, green, and blue) values are zero at the same time,
	// a special case is triggered in the EC and (probably device dependent) default values are
	// written instead.

	result = clevo_cc_uniwill_write_ec_ram(UW_EC_REG_KBD_BL_RGB_RED_BRIGHTNESS, tf_convert_rgb_range(red));
	if (result)
		return result;

	result = clevo_cc_uniwill_write_ec_ram(UW_EC_REG_KBD_BL_RGB_GREEN_BRIGHTNESS, tf_convert_rgb_range(green));
	if (result)
		return result;

	result = clevo_cc_uniwill_write_ec_ram(UW_EC_REG_KBD_BL_RGB_BLUE_BRIGHTNESS, tf_convert_rgb_range(blue));
	if (result)
		return result;

	result = clevo_cc_uniwill_read_ec_ram(UW_EC_REG_KBD_BL_RGB_MODE, &data);
	if (result)
		return result;

	result = clevo_cc_uniwill_write_ec_ram(UW_EC_REG_KBD_BL_RGB_MODE, data | UW_EC_REG_KBD_BL_RGB_MODE_BIT_APPLY_COLOR);
	if (result)
		return result;

	pr_debug("Wrote kbd color [%0#4x, %0#4x, %0#4x]\n", red, green, blue);

	return result;
}

static void clevo_cc_uniwill_leds_set_brightness(struct led_classdev *led_cdev __always_unused, enum led_brightness brightness) {
	int result = 0;

	result = clevo_cc_uniwill_write_kbd_bl_brightness_white_workaround(brightness);
	if (result) {
		pr_debug("clevo_cc_uniwill_leds_set_brightness(): clevo_cc_uniwill_write_kbd_bl_white() failed\n");
		return;
	}

	led_cdev->brightness = brightness;
}

static void clevo_cc_uniwill_leds_set_brightness_mc(struct led_classdev *led_cdev, enum led_brightness brightness) {
	int result = 0;
	struct led_classdev_mc *mcled_cdev = lcdev_to_mccdev(led_cdev);

	if (mcled_cdev->subled_info[0].intensity == 0 &&
	    mcled_cdev->subled_info[1].intensity == 0 &&
	    mcled_cdev->subled_info[2].intensity == 0) {
		pr_debug("clevo_cc_uniwill_leds_set_brightness_mc(): Trigger RGB 0x000000 special case\n");
		result = clevo_cc_uniwill_write_kbd_bl_brightness(0);
		if (result) {
			pr_debug("clevo_cc_uniwill_leds_set_brightness_mc(): clevo_cc_uniwill_write_kbd_bl_brightness() failed\n");
			return;
		}
	}
	else {
		result = clevo_cc_uniwill_write_kbd_bl_color(mcled_cdev->subled_info[0].intensity,
					       mcled_cdev->subled_info[1].intensity,
					       mcled_cdev->subled_info[2].intensity);
		if (result) {
			pr_debug("clevo_cc_uniwill_leds_set_brightness_mc(): clevo_cc_uniwill_write_kbd_bl_rgb() failed\n");
			return;
		}

		result = clevo_cc_uniwill_write_kbd_bl_brightness(brightness);
		if (result) {
			pr_debug("clevo_cc_uniwill_leds_set_brightness_mc(): clevo_cc_uniwill_write_kbd_bl_brightness() failed\n");
			return;
		}
	}

	led_cdev->brightness = brightness;
}

static struct led_classdev clevo_cc_uniwill_led_cdev = {
	.name = "white:" LED_FUNCTION_KBD_BACKLIGHT,
	.max_brightness = UNIWILL_KBD_BRIGHTNESS_MAX_WHITE,
	.brightness_set = &clevo_cc_uniwill_leds_set_brightness,
	.brightness = UNIWILL_KBD_BRIGHTNESS_DEFAULT_WHITE,
};

static struct mc_subled uw_mcled_cdev_subleds[3] = {
	{
		.color_index = LED_COLOR_ID_RED,
		.intensity = UNIWILL_KBD_COLOR_DEFAULT_RED,
#if LINUX_VERSION_CODE >= KERNEL_VERSION(7, 2, 0)
		.max_intensity = UNIWILL_KBD_INTENSITY_MAX_1_ZONE_RGB,
#endif
		.channel = 0
	},
	{
		.color_index = LED_COLOR_ID_GREEN,
		.intensity = UNIWILL_KBD_COLOR_DEFAULT_GREEN,
#if LINUX_VERSION_CODE >= KERNEL_VERSION(7, 2, 0)
		.max_intensity = UNIWILL_KBD_INTENSITY_MAX_1_ZONE_RGB,
#endif
		.channel = 0
	},
	{
		.color_index = LED_COLOR_ID_BLUE,
		.intensity = UNIWILL_KBD_COLOR_DEFAULT_BLUE,
#if LINUX_VERSION_CODE >= KERNEL_VERSION(7, 2, 0)
		.max_intensity = UNIWILL_KBD_INTENSITY_MAX_1_ZONE_RGB,
#endif
		.channel = 0
	}
};

static struct led_classdev_mc clevo_cc_uniwill_mcled_cdev = {
	.led_cdev.name = "rgb:" LED_FUNCTION_KBD_BACKLIGHT,
	.led_cdev.max_brightness = UNIWILL_KBD_BRIGHTNESS_MAX_1_ZONE_RGB,
	.led_cdev.brightness_set = &clevo_cc_uniwill_leds_set_brightness_mc,
	.led_cdev.brightness = UNIWILL_KBD_BRIGHTNESS_DEFAULT_1_ZONE_RGB,
	.num_colors = 3,
	.subled_info = uw_mcled_cdev_subleds
};

static const struct dmi_system_id force_no_ec_led_control[] = {
	{
		.matches = {
			DMI_MATCH(DMI_SYS_VENDOR, "TUXEDO"),
			DMI_MATCH(DMI_PRODUCT_SKU, "STELLARIS1XA05"),
		},
	},
	{
		.matches = {
			DMI_MATCH(DMI_SYS_VENDOR, "TUXEDO"),
			DMI_MATCH(DMI_PRODUCT_SKU, "STELLSL15I06"),
		},
	},
	{ }
};

static const struct dmi_system_id kbl_type_fixed_color_5_levels[] = {
	{
		.matches = {
			DMI_MATCH(DMI_SYS_VENDOR, "TUXEDO"),
			DMI_MATCH(DMI_BOARD_NAME, "GXxHRXx"),
		},
	},
	{
		.matches = {
			DMI_MATCH(DMI_SYS_VENDOR, "TUXEDO"),
			DMI_MATCH(DMI_BOARD_NAME, "GXxMRXx"),
		},
	},
	{
		.matches = {
			DMI_MATCH(DMI_SYS_VENDOR, "TUXEDO"),
			DMI_MATCH(DMI_BOARD_NAME, "XxHP4NAx"),
		},
	},
	{
		.matches = {
			DMI_MATCH(DMI_SYS_VENDOR, "TUXEDO"),
			DMI_MATCH(DMI_BOARD_NAME, "XxKK4NAx_XxSP4NAx"),
		},
	},
	{
		.matches = {
			DMI_MATCH(DMI_SYS_VENDOR, "TUXEDO"),
			DMI_MATCH(DMI_BOARD_NAME, "XxAR4NAx"),
		},
	},
	{
		.matches = {
			DMI_MATCH(DMI_SYS_VENDOR, "TUXEDO"),
			DMI_MATCH(DMI_BOARD_NAME, "XxGP4NAx"),
		},
	},
	{ }
};

int clevo_cc_uniwill_leds_init(struct platform_device *dev)
{
	int result = 0, i = 0;
	u8 data = 0;

	for (i = 0; i < 3; ++i) {
		if (i) {
			pr_err("Reading barebone ID failed. Retrying ...\n");
		}

		result = clevo_cc_uniwill_read_ec_ram(UW_EC_REG_BAREBONE_ID, &clevo_cc_uniwill_barebone_id);
		if (!result && clevo_cc_uniwill_barebone_id) {
			break;
		}
		msleep(200);
	}
	if (result || !clevo_cc_uniwill_barebone_id) {
		pr_err("Reading barebone ID failed.\n");
		return result;
	}
	pr_debug("EC Barebone ID: %#04x\n", clevo_cc_uniwill_barebone_id);

	// Some devices need this bit set for the keyboard backlight
	// to be controllable by the driver. On some devices, it's
	// set by default, but on some it's not enabled under certain
	// conditions, so we make sure it's always set.
	// Known affected devices:
	// - IBP Gen7-9
	// - Polaris Gen4-5
	clevo_cc_uniwill_read_ec_ram(UW_EC_REG_FEATURES_1, &data);
	data |= UW_EC_REG_FEATURES_1_BIT_FIXED_COLOR_5_ENABLE;
	clevo_cc_uniwill_write_ec_ram(UW_EC_REG_FEATURES_1, data);

	if (dmi_check_system(force_no_ec_led_control)) {
		pr_debug("Skip clevo_cc_uniwill_kb_backlight_type checks because of quirk.\n");
	}
	else if (clevo_cc_uniwill_barebone_id == UW_EC_REG_BAREBONE_ID_VALUE_PFxxxxx ||
		 clevo_cc_uniwill_barebone_id == UW_EC_REG_BAREBONE_ID_VALUE_PFxMxxx ||
		 clevo_cc_uniwill_barebone_id == UW_EC_REG_BAREBONE_ID_VALUE_PH4TRX1 ||
		 clevo_cc_uniwill_barebone_id == UW_EC_REG_BAREBONE_ID_VALUE_PH4TUX1 ||
		 clevo_cc_uniwill_barebone_id == UW_EC_REG_BAREBONE_ID_VALUE_PH4TQx1 ||
		 clevo_cc_uniwill_barebone_id == UW_EC_REG_BAREBONE_ID_VALUE_PH6TRX1 ||
		 clevo_cc_uniwill_barebone_id == UW_EC_REG_BAREBONE_ID_VALUE_PH6TQxx ||
		 clevo_cc_uniwill_barebone_id == UW_EC_REG_BAREBONE_ID_VALUE_PH4Axxx ||
		 clevo_cc_uniwill_barebone_id == UW_EC_REG_BAREBONE_ID_VALUE_PH4Pxxx) {
		clevo_cc_uniwill_kb_backlight_type = UNIWILL_KB_BACKLIGHT_TYPE_FIXED_COLOR;
		clevo_cc_uniwill_kbl_brightness_ec_controlled = true;
	}
	else if (dmi_check_system(kbl_type_fixed_color_5_levels)) {
		clevo_cc_uniwill_kb_backlight_type = UNIWILL_KB_BACKLIGHT_TYPE_FIXED_COLOR_5_LEVELS;
		clevo_cc_uniwill_kbl_brightness_ec_controlled = true;
	}
	else {
		result = clevo_cc_uniwill_read_ec_ram(UW_EC_REG_FEATURES_1, &data);
		if (result) {
			pr_err("Reading features 1 failed.\n");
			return result;
		}
		pr_debug("UW_EC_REG_FEATURES_1: 0x%02x\n", data);

		if (data & UW_EC_REG_FEATURES_1_BIT_1_ZONE_RGB_KB) {
			clevo_cc_uniwill_kb_backlight_type = UNIWILL_KB_BACKLIGHT_TYPE_1_ZONE_RGB;
			clevo_cc_uniwill_kbl_brightness_ec_controlled = true;
		}
	}
	pr_debug("Keyboard backlight type: 0x%02x\n", clevo_cc_uniwill_kb_backlight_type);

	if (clevo_cc_uniwill_kb_backlight_type == UNIWILL_KB_BACKLIGHT_TYPE_FIXED_COLOR) {
		pr_debug("Registering fixed color leds interface\n");
		if (clevo_cc_uniwill_kbl_brightness_ec_controlled)
			clevo_cc_uniwill_led_cdev.flags = LED_BRIGHT_HW_CHANGED;
		result = led_classdev_register(&dev->dev, &clevo_cc_uniwill_led_cdev);
		if (result) {
			pr_err("Registering fixed color leds interface failed\n");
			return result;
		}
	}
	else if (clevo_cc_uniwill_kb_backlight_type == UNIWILL_KB_BACKLIGHT_TYPE_FIXED_COLOR_5_LEVELS) {
		pr_debug("Registering fixed color 5 levels leds interface\n");
		clevo_cc_uniwill_led_cdev.max_brightness = UNIWILL_KBD_BRIGHTNESS_MAX_WHITE_5;
		if (clevo_cc_uniwill_kbl_brightness_ec_controlled)
			clevo_cc_uniwill_led_cdev.flags = LED_BRIGHT_HW_CHANGED;
		result = led_classdev_register(&dev->dev, &clevo_cc_uniwill_led_cdev);
		if (result) {
			pr_err("Registering fixed color 5 levels leds interface failed\n");
			return result;
		}
	}
	else if (clevo_cc_uniwill_kb_backlight_type == UNIWILL_KB_BACKLIGHT_TYPE_1_ZONE_RGB) {
		pr_debug("Registering single zone rgb leds interface\n");
		if (clevo_cc_uniwill_kbl_brightness_ec_controlled)
			clevo_cc_uniwill_mcled_cdev.led_cdev.flags = LED_BRIGHT_HW_CHANGED;
		result = devm_led_classdev_multicolor_register(&dev->dev, &clevo_cc_uniwill_mcled_cdev);
		if (result) {
			pr_err("Registering single zone rgb leds interface failed\n");
			return result;
		}
	}

	uw_leds_initialized = true;

	return 0;
}
EXPORT_SYMBOL(clevo_cc_uniwill_leds_init);

int clevo_cc_uniwill_leds_remove(struct platform_device *dev)
{
	int result = 0;

	if (uw_leds_initialized) {
		uw_leds_initialized = false;

		if (clevo_cc_uniwill_kb_backlight_type == UNIWILL_KB_BACKLIGHT_TYPE_FIXED_COLOR ||
		    clevo_cc_uniwill_kb_backlight_type == UNIWILL_KB_BACKLIGHT_TYPE_FIXED_COLOR_5_LEVELS) {
			led_classdev_unregister(&clevo_cc_uniwill_led_cdev);
		}
		else if (clevo_cc_uniwill_kb_backlight_type == UNIWILL_KB_BACKLIGHT_TYPE_1_ZONE_RGB) {
			devm_led_classdev_multicolor_unregister(&dev->dev, &clevo_cc_uniwill_mcled_cdev);
		}
	}

	return result;
}
EXPORT_SYMBOL(clevo_cc_uniwill_leds_remove);

clevo_cc_uniwill_kb_backlight_type_t clevo_cc_uniwill_leds_get_backlight_type_extern(void) {
	return clevo_cc_uniwill_kb_backlight_type;
}
EXPORT_SYMBOL(clevo_cc_uniwill_leds_get_backlight_type_extern);

void clevo_cc_uniwill_leds_restore_state_extern(void) {
	if (clevo_cc_uniwill_kb_backlight_type == UNIWILL_KB_BACKLIGHT_TYPE_FIXED_COLOR ||
	    clevo_cc_uniwill_kb_backlight_type == UNIWILL_KB_BACKLIGHT_TYPE_FIXED_COLOR_5_LEVELS) {
		if (clevo_cc_uniwill_write_kbd_bl_brightness_white_workaround(clevo_cc_uniwill_led_cdev.brightness)) {
			pr_debug("clevo_cc_uniwill_leds_restore_state_extern(): clevo_cc_uniwill_write_kbd_bl_white() failed\n");
		}
	}
	else if (clevo_cc_uniwill_kb_backlight_type == UNIWILL_KB_BACKLIGHT_TYPE_1_ZONE_RGB) {
		if (clevo_cc_uniwill_write_kbd_bl_color(clevo_cc_uniwill_mcled_cdev.subled_info[0].intensity,
					     clevo_cc_uniwill_mcled_cdev.subled_info[1].intensity,
					     clevo_cc_uniwill_mcled_cdev.subled_info[2].intensity)) {
			pr_debug("clevo_cc_uniwill_leds_restore_state_extern(): clevo_cc_uniwill_write_kbd_bl_rgb() failed\n");
		}
		if (clevo_cc_uniwill_write_kbd_bl_brightness(clevo_cc_uniwill_mcled_cdev.led_cdev.brightness)) {
			pr_debug("clevo_cc_uniwill_leds_restore_state_extern(): clevo_cc_uniwill_write_kbd_bl_brightness() failed\n");
		}
	}
}
EXPORT_SYMBOL(clevo_cc_uniwill_leds_restore_state_extern);

bool clevo_cc_uniwill_leds_notify_brightness_change_extern(void) {
	int result = 0;
	u8 data = 0, brightness = 0;

	if (uw_leds_initialized) {
		if (clevo_cc_uniwill_kbl_brightness_ec_controlled) {
			clevo_cc_uniwill_read_ec_ram(UW_EC_REG_KBD_BL_STATUS, &data);
			brightness = (data >> 5) & 0x07;
			if (clevo_cc_uniwill_kb_backlight_type == UNIWILL_KB_BACKLIGHT_TYPE_FIXED_COLOR ||
			    clevo_cc_uniwill_kb_backlight_type == UNIWILL_KB_BACKLIGHT_TYPE_FIXED_COLOR_5_LEVELS) {
				clevo_cc_uniwill_led_cdev.brightness = brightness;
				led_classdev_notify_brightness_hw_changed(&clevo_cc_uniwill_led_cdev, clevo_cc_uniwill_led_cdev.brightness);
				return true;
			}
			else if (clevo_cc_uniwill_kb_backlight_type == UNIWILL_KB_BACKLIGHT_TYPE_1_ZONE_RGB) {
				result = 0;
				if (clevo_cc_uniwill_mcled_cdev.led_cdev.brightness == brightness) {
					// Workaround for devices where EC does not react to FN+space in manual mode (know device: Polaris Gen2)
					result = clevo_cc_uniwill_write_kbd_bl_brightness((brightness + 1) % 5);
					if (result) {
						pr_debug("clevo_cc_uniwill_leds_set_brightness_mc(): clevo_cc_uniwill_write_kbd_bl_brightness() failed\n");
					}
					else {
						brightness = (brightness + 1) % 5;
					}
				}
				if (!result) {
					clevo_cc_uniwill_mcled_cdev.led_cdev.brightness = brightness;
					led_classdev_notify_brightness_hw_changed(&clevo_cc_uniwill_mcled_cdev.led_cdev, clevo_cc_uniwill_mcled_cdev.led_cdev.brightness);
				}
				return true;
			}
		}
	}
	return false;
}

MODULE_LICENSE("GPL");

#endif // UNIWILL_LEDS_H
