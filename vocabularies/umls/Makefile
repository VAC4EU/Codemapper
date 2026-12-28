# Every path is anchored to this file's directory, so the Makefile works from
# anywhere (`make -f vocabularies/umls/Makefile …`). `comap` is expected on PATH.
HERE := $(patsubst %/,%,$(dir $(abspath $(lastword $(MAKEFILE_LIST)))))

$(if $(UMLS_VERSION),,$(error UMLS_VERSION is not set, e.g. UMLS_VERSION=2025AB))

UMLS_DIR = $(HERE)/$(UMLS_VERSION)
UMLS_FULL = $(UMLS_VERSION)-full
UMLS_FULL_ZIP = umls-$(UMLS_FULL).zip
ZIP = $(UMLS_DIR)/$(UMLS_FULL_ZIP)
# Where `comap … umls --version $(UMLS_VERSION)` looks for the RRF files.
META_DIR = $(UMLS_DIR)/$(UMLS_FULL)/$(UMLS_VERSION)/META

UMLS_FULL_URL = https://download.nlm.nih.gov/umls/kss/$(UMLS_VERSION)/$(UMLS_FULL_ZIP)
UTS_DOWNLOAD = https://uts-ws.nlm.nih.gov/download

# RRF files read by the comap UMLS importer, kept gzipped.
REQUIRED_RRF = MRSAB MRCONSO MRRANK MRREL MRHIER MRSTY
REQUIRED_RRF_PATTERNS = $(patsubst %,'*%.RRF*.gz',$(REQUIRED_RRF))

.PHONY: download expand unexpand

download: $(ZIP)

expand: $(META_DIR)/.expanded

$(ZIP):
	@mkdir -p $(UMLS_DIR)
	curl --fail -o $@.part "$(UTS_DOWNLOAD)?url=$(UMLS_FULL_URL)&apiKey=$(UTS_API_KEY)"
	mv $@.part $@

# unzip exits with 11 when an archive has none of the requested files.
$(META_DIR)/.expanded: $(ZIP)
	cd $(UMLS_DIR) && unzip -o $(UMLS_FULL_ZIP) '$(UMLS_FULL)/*-meta.nlm'
	cd $(UMLS_DIR)/$(UMLS_FULL) && for nlm in *-meta.nlm; do \
		unzip -o "$$nlm" $(REQUIRED_RRF_PATTERNS) || [ $$? -eq 11 ] || exit 1; \
	done
	rm $(UMLS_DIR)/$(UMLS_FULL)/*-meta.nlm
	touch $@

unexpand:
	rm -rf $(UMLS_DIR)/$(UMLS_FULL)
