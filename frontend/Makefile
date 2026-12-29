CODEMAPPER_BASE_HREF = https://codemapper.vac4eu.org/

.PHONY: dist-codemapper
dist-codemapper:
	ng build --configuration codemapper --base-href $(CODEMAPPER_BASE_HREF) --output-path $@

CODEMAPPER_TESTING_BASE_HREF = https://app.vac4eu.org/codemapper-testing/

.PHONY: dist-testing
dist-testing:
	ng build --configuration testing --base-href https://app.vac4eu.org/codemapper-testing/ --output-path $@
