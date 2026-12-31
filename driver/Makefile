# SPDX-License-Identifier: GPL-2.0+
# Build the Clevo Control Center kernel modules against the running kernel.
KDIR ?= /lib/modules/$(shell uname -r)/build

all:
	$(MAKE) -C $(KDIR) M=$(CURDIR) modules

clean:
	$(MAKE) -C $(KDIR) M=$(CURDIR) clean
