<menu-banner>
  <!-- <mat-icon>notifications</mat-icon> -->
  CodeMapper: News
  <login-link onTheRight></login-link>
</menu-banner>

<section class="center-content">

December 30, 2026
-------

- new backend: support multiple vocabulary versions, improve support for
  non-UMLS vocabularies and for codes that are not (yet) assigned to a concept
- improve and correct remap: handle multiple vocabulary versions, move (custom)
  codes to concepts when they become assigned
- exported codelists: added vocabulary versions and the full list of associated
  concepts, fix export of unassigned codes
- codes without assigned concept are not displayed under "Concepts" anymore, but
  only under "Codes"

August 31, 2026
---

- download metadata one-by-one
- EDF templates
- enter EDF in mapping creation
- drop-down menu for download filters

August 27, 2026
---

- improve performance for large mappings

July 20, 2026
---

- filter code lists by coding systems and tags
- filter concepts and codes by tags

June 24, 2026
---

- migration of CodeMapper to a new server

June 16, 2026
---

- links to navigate from concepts to codes and from codes to concepts (<mat-icon
  style="font-size:1em;width:1em;height:1em;">open_in_new</mat-icon>)
- various improvements of the user interface
- include EDF and review in copy


April 1, 2026
---

- rename and delete folders (administrators only)
- bug fixes: #72, #78, #80, #81

January 16, 2026
---

- editor for event definition form (purely descriptive)

December 31, 2025
---

- fixes for batch download

December 3, 2025
---

- vocabulary updates: UMLS 2025AB + MEDCODEID 202506
- messages about changed custom-status of codes in remap

October 7, 2025
---

- copy mappings from other folders

September 28, 2025
---

- edit custom vocabularies
- bulk add/remove projects in metadata 

September 17, 2025
---

- import codelists into existing mappings
- download progressively and any number of mappings

August 13, 2025
---

- unify creation of mappings from EDF, codelist, or empty
- display mapping definitions

August 3, 2025
---

- display, edit and filter by mapping metadata in project view
- configure inclusion of descendant codes per mapping
- metadata download
- start batch processing of mappings

May 31, 2025
---

- import SharePoint mappings
- system/abbr/type/definition in folder list
- sort, filter, delete mappings
- UMLS 2025AA

March 5, 2025
---

- show last modification time in the list of mappings
- sort mappings by type, system, name
- mark imported mappings and invite for review

March 3, 2025
----

- no more concept tags, tag associated codes instead
- improve codelist import, detect contradicting tags
- correct interaction between selected and filtered concepts and codes
- scrollable tables for concepts and codes
- delete mappings
- UI improvements

November 24, 2024
-------

- complete overhaul of the user interface
- integration of non-umls coding systems (ICD10DA, RCD2, MEDCODEID, ICDO3)
- view coding systems, and create custom coding systems
- import mappings from CSV files
- remap a mapping using the latest UMLS data
- download all mappings of a folder
- basic administration for mappings
- review on codes
- view, select and tag codes per coding system, and create custom codes
- faster descendant codes
- update UMLS to version 2024AB

October 4, 2023
----

- update UMLS to version 2023AA
- update SNOMED-CT transitive closures to version 202309

May 8, 2023
----

Logic change:

- exclude terms when their types are classified as obsolete, entry_term, or
  attribute in
  <https://www.nlm.nih.gov/research/umls/knowledge_sources/metathesaurus/release/abbreviations.html#tty_class>

Bugfix:

- exclude unselected codes from download

Feature:

- include creation date in Excel download

April 10, 2023
----

- improved review functionality
- upgrade UMLS to version 2022AB, SNOMED-CT descendents to version 20230301

September 19, 2022
------------------

- faster retrieval of descendant codes for the other UMLS vocabularies
- bug fix: repeat codes for different tags in download

September 14, 2022
------------------

- faster and more reliable retrieval of descendant codes for SNOMED-CT

July 3, 2022
--------------

- update UMLS to version 2022AA
- optional download of descendant codes

June 10, 2022
--------------

- disabled descendant codes in download due to an server error in the SNOMED-CT API used by CodeMapper

May 1, 2022
--------------

Features

- include descendant codes when dowloading a mapping to a file (retrieved from the Snowstorm API for SNOMED-CT, and from the UMLS otherwise)
- download mappings as text file (tab-separated values/TSV)

Bug fixes

- descriptive message instead of error when creating the mapping before
  searching concepts

January 20, 2022
----------------

Feature

- (this) news page

Bug fix

- scroll only concepts grid, keep operation buttons and column headers

November 1, 2021
----------------

Bug fixes

- keep concept search constantly working
- prevent content trimming in embedding on vac4eu.org website
- sort projects and case definitions in overview
- avoid vertical scroll in mapping

October 19, 2021
----------------

Bug fix

- output each line of the textual case definition in an individual line during
  Excel export to obey limit on text size

April 2019
----------

Feature

- Administration interface

since 2019
----------

Development under the VAC4EU project.

2017
----

Published as

> Becker BFH, Avillach P, Romio S, van Mulligen EM, Weibel D, Sturkenboom MCJM,
> Kors J: CodeMapper: *Semi-automatic coding of case definitions. A contribution
> from the ADVANCE project.* Pharmacoepidemiology and Drug Safety 2017.
> <doi:10.1002/pds.4245>

2015 - 2018
-----------

Development under the IMI ADVANCE project at the Erasmus Medical Center,
Rotterdam.

</section>
