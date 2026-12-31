// SPDX-License-Identifier: GPL-2.0+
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

#define pr_fmt(fmt) "clevo_cc_core" ": " fmt

#include "clevo_cc_common.h"
#include "clevo_keyboard.h"
#include "uniwill_keyboard.h"
#include <linux/mutex.h>
#include <asm/cpu_device_id.h>
#include <asm/intel-family.h>
#include <linux/mod_devicetable.h>

MODULE_AUTHOR("TUXEDO Computers GmbH <tux@tuxedocomputers.com>");
MODULE_DESCRIPTION("Clevo Control Center keyboard & backlight driver (derived from tuxedo-drivers)");
MODULE_AUTHOR("Clevo Control Center contributors");
MODULE_LICENSE("GPL");

static DEFINE_MUTEX(clevo_cc_init_driver_lock);

// sysfs device function
static ssize_t fn_lock_show(struct device *dev,
		struct device_attribute *attr,
		char *buf)
{
	// one sysfs device for clevo or uniwill
	return current_driver->fn_lock_show(dev, attr, buf);
}

// sysfs device function
static ssize_t fn_lock_store(struct device *dev,
		struct device_attribute *attr,
		const char *buf, size_t size)
{
	return current_driver->fn_lock_store(dev, attr, buf, size);
}

static DEVICE_ATTR_RW(fn_lock);

// static struct cc_kbd_driver *driver_list[] = { };

static int cc_input_init(const struct key_entry key_map[])
{
	int err;

	cc_input_device = input_allocate_device();
	if (unlikely(!cc_input_device)) {
		CC_ERROR("Error allocating input device\n");
		return -ENOMEM;
	}

	cc_input_device->name = "Clevo Control Center Keyboard";
	cc_input_device->phys = DRIVER_NAME "/input0";
	cc_input_device->id.bustype = BUS_HOST;
	cc_input_device->dev.parent = &cc_platform_device->dev;

	if (key_map != NULL) {
		err = sparse_keymap_setup(cc_input_device, key_map, NULL);
		if (err) {
			CC_ERROR("Failed to setup sparse keymap\n");
			goto err_free_input_device;
		}
	}

	err = input_register_device(cc_input_device);
	if (unlikely(err)) {
		CC_ERROR("Error registering input device\n");
		goto err_free_input_device;
	}

	return 0;

err_free_input_device:
	input_free_device(cc_input_device);

	return err;
}

struct platform_device *clevo_cc_init_driver(struct cc_kbd_driver *tk_driver)
{
	int err;
	struct platform_device *new_platform_device = NULL;

	CC_DEBUG("init driver start\n");

	mutex_lock(&clevo_cc_init_driver_lock);

	if (!IS_ERR_OR_NULL(cc_platform_device)) {
		// If already initialized, don't proceed
		CC_DEBUG("platform device already initialized\n");
		goto init_driver_exit;
	} else {
		// Otherwise, attempt to initialize structures
		CC_DEBUG("create platform bundle\n");
		new_platform_device = platform_create_bundle(
			tk_driver->platform_driver, tk_driver->probe, NULL, 0, NULL, 0);

		cc_platform_device = new_platform_device;

		if (IS_ERR_OR_NULL(cc_platform_device)) {
			// Normal case probe failed, no init
			goto init_driver_exit;
		}

		CC_DEBUG("initialize input device\n");
		if (tk_driver->key_map != NULL) {
			err = cc_input_init(tk_driver->key_map);
			if (unlikely(err)) {
				CC_ERROR("Could not register input device\n");
				tk_driver->input_device = NULL;
			} else {
				CC_DEBUG("input device registered\n");
				tk_driver->input_device = cc_input_device;
			}
		}

		// set current driver (clevo or uniwill)
		current_driver = tk_driver;

		// test for fn lock and create sysfs device
		if (current_driver->fn_lock_available()) {
			err = device_create_file(&cc_platform_device->dev, &dev_attr_fn_lock);
			if(err)
				pr_err("device_create_file for fn_lock failed\n");
		} else {
			pr_debug("FnLock not available\n");
		}
	}

init_driver_exit:
	mutex_unlock(&clevo_cc_init_driver_lock);
	return new_platform_device;
}
EXPORT_SYMBOL(clevo_cc_init_driver);

static void __exit cc_input_exit(void)
{
	if (unlikely(!cc_input_device)) {
		return;
	}

	input_unregister_device(cc_input_device);
	{
		cc_input_device = NULL;
	}

}

void clevo_cc_remove_driver(struct cc_kbd_driver *tk_driver)
{
	bool specified_driver_differ_from_used =
		tk_driver != NULL && 
		(
			strcmp(
				tk_driver->platform_driver->driver.name,
				current_driver->platform_driver->driver.name
			) != 0
		);

	if (specified_driver_differ_from_used)
		return;

	device_remove_file(&cc_platform_device->dev, &dev_attr_fn_lock);

	CC_DEBUG("cc_input_exit()\n");
	cc_input_exit();
	CC_DEBUG("platform_device_unregister()\n");
	if (!IS_ERR_OR_NULL(cc_platform_device)) {
		platform_device_unregister(cc_platform_device);
		cc_platform_device = NULL;
	}
	CC_DEBUG("platform_driver_unregister()\n");
	if (!IS_ERR_OR_NULL(current_driver)) {
		platform_driver_unregister(current_driver->platform_driver);
		current_driver = NULL;
	}

}
EXPORT_SYMBOL(clevo_cc_remove_driver);

static int __init clevo_cc_core_init(void)
{
	CC_INFO("module init\n");

	return 0;
}

static void __exit clevo_cc_core_exit(void)
{
	CC_INFO("module exit\n");

	if (cc_platform_device != NULL)
		clevo_cc_remove_driver(NULL);
}

module_init(clevo_cc_core_init);
module_exit(clevo_cc_core_exit);
