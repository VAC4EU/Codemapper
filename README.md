# CodeMapper: Semi-automatic coding of case definitions

CodeMapper assists in the creation of code sets from case definitions, for
several coding systems simultaneously while keeping a record of the complete
mapping process.

The CodeMapper web application is available at <https://codemapper.vac4eu.org/>.

## Background

More details about the background, implementation, and effectiveness of the
approach are documented in our article:

>  Mohammadi S, Riera-Arnau J, Becker BFH, Duran CE, Rebordosa C, Fortuny J,
>  Arana A, Ehrenstein V, Girardi A, Hyeraci G, Roberto G, Hoxhaj V, Andaur
>  Navarro CL, Gutierrez L, Margulis AV, Aurelius T, Morris DE, Martin S, Weibel
>  D, Sturkenboom MCJM: Developing and harmonising codelists for multi-database
>  studies: A scalable application of the VAC4EU CodeMapper platform. medRxiv
>  2026.12.24.26371415; doi: https://doi.org/10.64898/2026.12.24.26371415

> Becker BFH, Avillach P, Romio S, van Mulligen EM, Weibel D, Sturkenboom MCJM, Kors J:
> CodeMapper: Semi-automatic coding of case definitions. A contribution from the ADVANCE
> project. Pharmacoepidemiology and Drug Safety 2017. doi:10.1002/pds.4245
> ([link](http://onlinelibrary.wiley.com/doi/10.1002/pds.4245/full))

<!-- TODO webinar -->

## Coding systems

CodeMapper supports many coding systems. Most come from the Unified Medical
Language System (UMLS), for example ICD10CM and SNOMEDCT_US. The UMLS concepts
connect the codes of the different coding systems.

CodeMapper also supports these coding systems from other sources:

- `ICD10`: International Classification of Diseases, 10th Revision, WHO
  version 2019. (The UMLS has only an older version.)
- `ICD10DA`: ICD-10, Danish Edition
- `ICDO3`: International Classification of Diseases for Oncology, 3rd Edition,
  Morphology
- `ICPC2B`: ICPC-2B, Norwegian Extension of the International Classification of
  Primary Care, 2nd Edition
- `MEDCODEID`: CPRD Aurum Medical Dictionary
- `RCD2`: Read Codes Version 2

A coding system can have more than one version. When a newer version is
available, a mapping can be remapped to update the codes to the new coding
system version.

See [vocabularies/README.md](vocabularies/README.md) for the configuration of the
coding systems, the import, and how to add a version.
