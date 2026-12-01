#!/bin/sh
# Downloads the manuals listed in catalog.md (downloaded = yes) from a
# bitsavers mirror into manuals/pdf/. Files from bitsavers /pdf/ land at
# pdf/<path>; files from bitsavers /components/ land at pdf/components/<path>.
#
# Bitsavers asks bulk downloaders to use a mirror. Override with
#   MIRROR=http://some.mirror/ ./fetch.sh
# The script runs sequentially with a pause between files, resumes partial
# downloads and skips files that are already complete.
set -eu

MIRROR=${MIRROR:-http://bitsavers.trailing-edge.com/}
DELAY=${DELAY:-2}
cd "$(dirname "$0")"
DEST=pdf

urlencode() {
    printf '%s' "$1" | sed -e 's/%/%25/g' -e 's/ /%20/g' -e 's/#/%23/g' -e 's/&/%26/g' -e 's/+/%2B/g'
}

fail=0
while IFS= read -r path; do
    [ -n "$path" ] || continue
    case $path in
        components/*) remote=$path ;;
        *) remote=pdf/$path ;;
    esac
    out=$DEST/$path
    if [ -f "$out" ]; then
        continue
    fi
    mkdir -p "$(dirname "$out")"
    echo "fetch $path"
    if curl -fsSL --retry 3 --retry-delay 10 -C - -o "$out.part" "$MIRROR$(urlencode "$remote")"; then
        mv "$out.part" "$out"
    else
        echo "FAILED $path" >&2
        fail=1
    fi
    sleep "$DELAY"
done <<'LIST'
ansi/X3/X3.131-1986_SCSI.pdf
ansi/X3/X3.131-1994_SCSI-2.pdf
fips/FIPS_131_SCSI.pdf
ansi/X3/SASI_Preliminary_May81.pdf
ansi/X3/SASI_revC_Jan82.pdf
ansi/X3/X3T9.3_185_RevE_SASI_Apr82.pdf
ansi/X3/SADI_Jun81.pdf
shugart/SASI/SASI_Design_Specifications_Rev_F_198210.pdf
tandbergData/qic_tape/5447_The_QIC-24_and_QIC-02_Standards_Revision_D_Nov1983.pdf
archive/QIC-02_Rev_D_Specification_Sep82.pdf
qic/QIC036.pdf
seagate/scsi/77738479J_SCSI_Interface_Product_Manual_Volume_2_199904.pdf
seagate/scsi/77738479H_SCSI-2_SCSI-3_Interface_Product_Manual_Volume_2_Version_2.pdf_199708.pdf
cdc/discs/wren/77738479C_Seagate_SCSI-2_Product_Manual_Volume_2_Version_2_Oct93.pdf
seagate/scsi/75789509C_SCSI_Interface_Ultra_320_Ultra_160_Product_Manual_Volume_2_200402.pdf
seagate/scsi/100293068J_SCSI_Commands_Reference_FC_SAS_201610.pdf
ibm/pc/ps2/GG24-3507-00-SCSI_-_Architecture_and_Implementation_199003.pdf
knowledgeTek/KnowledgeTek_-_SCSI_The_Nuts_and_Bolts_199605.pdf
santaClaraUniversity/IIST/SCSI_Technology_Course_1990.pdf
adsi/ADSI_SCSI_Guidebook_Jun85.pdf
components/ncr_symbios/scsi/NCR_SCSI_Engineering_Notebook_Rev2_Oct85.pdf
components/ncr_symbios/scsi/348-00342A_SCSI_Interface_Chip_Functional_Definition_Jul1982.pdf
cdc/discs/wren/64721700B_Interface_Specification_for_CDC_SCSI_19860407.pdf
quantum/Q200/Q200_SCSI_Command_Set_1986.pdf
cdc/discs/wren/Wren_2/77738148B_Interface_Specification_for_WREN_II-SCSI_SASI_SUBSET_94151_198511.pdf
cdc/discs/wren/Wren_2/77738208_94151_Wren_II_SCSI_Product_Specification_Oct85.pdf
cdc/discs/wren/Wren_3/77765250D_94211_Wren_III_Half-Height_SCSI_Product_Specification_Jul88.pdf
cdc/discs/wren/Wren_4/77738386B_Product_Specification_for_WREN_IV_SCSI_Model_94171_198710.pdf
cdc/discs/wren/Wren_5/77765336A_94181_Wren_V_SCSI_Product_Spec_Aug1988.pdf
cdc/discs/wren/Wren_7/77765417F_ST41200N_Product_Manual_May92.pdf
seagate/scsi/ST-225N_Apple20/36015-001G_ST225N_OEM_Manual_198511.pdf
seagate/scsi/36045-001C_ST125N_ST138N_ST157N_Product_Manual_Mar88.pdf
seagate/scsi/ST-157N_Apple/ST157N_Microcode_Class_19871119.pdf
seagate/scsi/36034-001B_ST251N_ST277N_Product_Manual_Mar87.pdf
seagate/scsi/hawk/77738476D_Hawk_1_Family_Product_Manual_199406.pdf
seagate/scsi/barracuda/88329030C_Barracuda_9_ST19171_PM_Vol_1_199707.pdf
seagate/scsi/Seagate_Osage_Kiowa_SCSI_II_Logging_199201.pdf
quantum/ProDrive/Quantum_ProDrive_40S_80S_Product_Manual_Jun88.pdf
quantum/Q200/81-45416_Q200_Series_Programmers_Manual_Nov87.pdf
quantum/Q200/81-45528_Q200_Series_Technical_Reference_Manual_1987.pdf
quantum/Empire/81-103983-02_Empire_540_1080S_Product_Manual_199402.pdf
quantum/Maverick/81-106845-02_Maverick_270_540S_Product_Manual_199408.pdf
quantum/Grand_Prix/81-107635-01_Grand_Prix_XP34301S_XP32151S_Product_Manual_199503.pdf
maxtor/scsi/1018328_LXT-200_OEM_Technical_Manual_198906.pdf
maxtor/scsi/1028044A_MXT-1240S_OEM_Technical_Manual_199201.pdf
fujitsu/disk/M262XS/43FH5057E-02_M262xS_OEM_Manual_SCSI_Logical_Specification_199107.pdf
fujitsu/disk/M261XT/41FH5058E-02_M261x_Intelligent_Disk_Drives_OEM_Manual_199010.pdf
fujitsu/disk/FS810125-01B_M2266S_Technical_Handbook_Aug90.pdf
hp/disc/scsi/97556_97558_97560_SCSI_Technical_Reference_Aug90.pdf
hp/disc/scsi/C2233_C2234_C2235_SCSI_Technical_Reference_Oct90.pdf
hp/disc/scsi/5960-8345_C3007_C3009_C3010_Technical_Reference_Apr92.pdf
hp/disc/scsi/3.5_Inch_Standard_Firmware_May94.pdf
hp/disc/scsi/97540_SCSI_Technical_Reference_Sep90.pdf
hp/disc/scsi/C2486_C2488_C2490_Technical_Reference_Jan93.pdf
hp/disc/scsi/5959-1412_9753XS_9753T_9753S_OEM_Dec88.pdf
ibm/dasd/scsi/S39H-2860-05_DORS-31080_32160_SCSI-3_80-pin_SE_Rev_3.0_199606.pdf
ibm/dasd/scsi/S25L-1252-04_DNES-318350_309170_Drive_Specifications_Rev1.2_199907.pdf
conner/disk/00501-012_Conner_CP3024_Product_Manual_198910.pdf
conner/disk/00501-045_Conner_CP30064_CP30084_CP30104_Product_Manual_199107.pdf
conner/disk/CP-3401_Technical_Manual_198804.pdf
hitachi/disk/Hitachi_DK512S_OEM_Manual_Aug85.pdf
amcodyne/7110/SCSI_Implementation_on_7110S.pdf
rodime/Rodime_RO3000/PRO-00077r6_RO_3000_Series_Product_Specification_1987.pdf
syquest/58082-001revC_SQ555_OEM_Ref_Jun90.pdf
syquest/syjet/112857-001A_Syquest_SyJet_SCSI_Technical_Reference_1997.pdf
sony/mo/SMO-D501_650Mb_Magneto_Optical_Disk_Drive_Specifications_V1.0.pdf
sony/mo/SMO-E501_Specifications_and_Operating_Instructions_1990.pdf
cdc/opticalStorageIntl/75114906A_OSI_SCSI_LD_1200_Maint_1984.pdf
optimem/080129_03_SCSI_IntfMan_Oct85.pdf
components/cirrusLogic/_dataSheets/CL-SM331_SCSI_Optical_Disk_Controller_199104.pdf
daynaCommunications/DaynaFILE/DaynaFile-UserManual.pdf
teac/FC-1/FD-235HS-1100_Specification.pdf
pioneer/cdrom/SCSI_Optical_Drive_Summary.pdf
toshiba/cdrom/Toshiba_CD-ROM_SCSI-2_Interface_Specifications_Version_5.0_Sep90.pdf
toshiba/cdrom/XM-3301B_2X/Toshiba_XM-3301B_Product_Specification_Rev_2_Jul91.pdf
toshiba/cdrom/Toshiba_XM-3200B_3201B_Instruction_Manual_Jul1989.pdf
toshiba/cdrom/XM-6401B_40X_SCSI/XM-6401B_productspec.pdf
sony/cdrom/CDU541-25_AppleCD_150/Sony_CDU-541_SCSI_Interface_Manual_Mar1990.pdf
sony/cdrom/CDU625_24X_SCSI/cdu625_24x_scsi_cd-rom.pdf
sony/cdrom/user_man/cdu415_12x_scsi_cd-rom.pdf
sony/cdrom/user_man/cdu924s_4x_scsi_cd-r.pdf
sony/cdrom/user_man/cdu926s_6x_scsi_cd-r.pdf
sony/cdrom/user_man/cdu948s_8x_scsi_cd-r.pdf
nec/cdrom/NEC_CDR-75_CDR-77_SCSI_Specifications.pdf
nec/cdrom/NEC_CD-3010_SCSI_40x/CD-3010_UM.pdf
pioneer/cdrom/OB-U0077C_CD-ROM_SCSI-2_Command_Set_V3.1_19970626.pdf
pioneer/cdrom/DR-566-506S_32X_SCSI2_Spec.pdf
pioneer/dvd/DVD_Command_Set.pdf
pioneer/dvd/BDR-203_BDC-203_Command_Reference_Manual_1.01_200902.pdf
panasonic/cdrom/CR-501_Product_Specification_Dec90.pdf
panasonic/cdrom/CW-7503_20X_SCSI/CW-7503_UM.pdf
plextor/manuals/PX-43CH_PX-45CH_Manual_199406.pdf
plextor/manuals/PX-63CS_PX-65CS_Manual_199503.pdf
texel/Texel_DMxx28_CDROM_SCSI_V1_23_June_1993.pdf
dec/disc/rrd40/EK-RRD40-OM-001_RDD40_Optical_Drive_Owner_Manual_198809.PDF
toshiba/cdrom/specs/Toshiba_1992_Specs.pdf
tandbergData/qic_tape/4100/6047-1_TDC-4100_SCSI-2_Interface_Functional_Specification_Aug1991.pdf
tandbergData/qic_tape/4100/6009-1_TDC-4100_Series_Reference_Manual_Jun1991.pdf
tandbergData/qic_tape/4000/423042_TDC_4000_Series_SCSI-2_Interface_Functional_Specifications_May97.pdf
tandbergData/qic_tape/4000/430508_TDC_4000_Series_Reference_manual_Aug97.pdf
tandbergData/qic_tape/3620_3640_3660/TDC_3620_3640_3660_Reference_Manual.pdf
tandbergData/qic_tape/71T0251_TDC_Quick_Sheet_Apr93.pdf
tandbergData/431855_SLR_Tape_Storage_Installation_and_Users_Guide_Aug03.pdf
exabyte/Tandberg_Data_Media_Compatibility_2007.pdf
archive/viper/21391-001_Viper_SCSI_2060S_2150S_Product_Manual_Jun88.pdf
archive/python/27296-002_Archive_Python_4322_4542_DDS-DC_DAT_Product_Description_Jan92.pdf
wangtek/63156-001_5525ES_oem_1990.pdf
cipher/540/799906-001_540scsi_Jul87.pdf
emulex/MT0251001-F_MT02_Titleist_Tape_Controller_Technical_Manual_Aug87.pdf
emulex/MT0251001-D_MT02tech_Jun86.pdf
adaptec/ACB-3530/400112-00A_ACB-3530_SCSI_to_QIC-36_Users_Manual_Jun85.pdf
components/ncr_symbios/scsi/ADP-55_SCSI_to_QIC36/ADP-55_SCSI_to_QIC36_Controller_Oct86.pdf
exabyte/8200/510005-006_Exabyte_EXB-8200_Product_Spec_Oct1990.pdf
exabyte/8200/510006-007_EXB-8200_User.pdf
exabyte/8205_8505/510503-004_EXB-8205_8505_Standard_and_XL_SCSI_Reference_199405.pdf
exabyte/8500/510201-002_EXB-8500_User.pdf
exabyte/8700/312605-001_EXB-8700_SCSI_Reference_199507.pdf
exabyte/Eliant_820/316869-002_Eliant_820_SCSI_Reference_199701.pdf
exabyte/Mammoth/306482-006_Mammoth_Tape_Drive_Product_Specification_199901.pdf
exabyte/VXA/1009566-001_VXA-2_SCSI_Reference_200605.pdf
hp/tape/88780/5959-3542_88780_SCSI_Interface_Spec_Jan90.pdf
hp/tape/dat/C1503A/C1503-90900_35470A_DDS-1_OEM_Product_Manual_Jun91.pdf
hp/tape/dat/C1533A/C1533-90900_C1533A_DDS-2_OEM_Product_Manual_199305.pdf
hp/tape/dat/C1534A/C1534-90912_HP_DDS_Technical_Manual_Volume_2_Integration_Guide_Ed6.2_199710.pdf
hp/tape/dat/DDS_VOL5_UNIX_Ed9_200301.pdf
hp/tape/dat/DAT_Unix_Configuration_Guide_Switch_Settings_1997.pdf
seagate/tape/10002663-003_Seagate_DAT_Tape_Drives_and_Autoloaders_SCSI_Manual_199702.pdf
seagate/tape/10004436-002B_STDX24000N_Scorpion_24_DDS-3_Product_Manual_May1998.pdf
seagate/tape/10003475-001_Seagate_2000_4000_8000_Product_Description_199702.pdf
sony/dat/SDT-7000_DDS-2/SDT-7000_DDS-2_Product_Description_V1.1_199606.pdf
sony/dat/SDT-9000_DDS-3/SDT-9000_DDS-3_Product_Description_V1.1_199802.pdf
sony/dat/SDT-10000/STD-10000_11000_DDS-4_Product_Description_V1.2_199907.pdf
quantum/DLT/DLT4000/81-60043-01_DLT4000_4500_4700_Product_Manual_199603.pdf
quantum/DLT/DLT2000/81-109132-03_DLT2000_2500_2700_Product_Manual_199601.pdf
quantum/DLT/Quantum_DLTtape_Handbook_8ed_2001.pdf
dec/magtape/tz8x/EK-OTF85-OM-002_Tx85_Series_Cartridge_Tape_Subsystem_Owners_Manual_199111.pdf
dec/magtape/tz8x/EK-TZ86M-IN-A01_TZ8x_Magnetic_Tape_Drive_Installation_199309.pdf
dec/magtape/tsz07/EK-TSZ07-TM-003_TSZ07_Technical_Manual_199210.pdf
kennedy/96xx/93-09612-103_96x2_SyncSCSI_Ctlr_Oper_Oct90.pdf
kennedy/96xx/93-09612-101_96x2_SCSI_Ctlr_Oper_Jun90.pdf
kennedy/96xx/93-09612-999_SCSI_Maint_Feb89.pdf
cdc/magtape/92181/49769050D_92181_SCSI_Sep88.pdf
m4data/124768_9914_Enhanced_SCSI_User_Man_Jun92.pdf
m4data/121780_9914_SCSI_Intf_User_Man_Aug92.pdf
m4data/124658_Super_SCSI_Interface_Users_Manual_Mar1994.pdf
qualstar/500300_3400_User_manual_Rev_U.pdf
exabyte/690D_Library/329621-001_690D_Library_SCSI_Reference_199812.pdf
quantum/DLT/ACL2640/6207141-05_Ver_5_Rel_0_ACL_2640_InstallationGguide_1999.pdf
cmd/CMD_SCSI_Library_Manager_Management_Guide_Jun91.pdf
dec/magtape/tz8x/EK-TF857-SM-004_TF_TZ_800-Series_Magazine_and_Cartridge_Tape_Subsystem_Service_Manual_199306.pdf
daynaCommunications/DaynaPORT/pocket_scsiLINK/22099_DaynaPORT_Pocket_SCSI_Link_Users_Guide_Sep95.pdf
asante/06-00075-00A_Asante_EN_SC_Installation_Guide_Apr93.pdf
ricoh/IS510_IS520_refMan_1995.pdf
apple/service/Apple_Service_Technical_Procedures_Apple_Scanner-Oct_1991.pdf
adaptec/ACB-4000/500504-00_ACB-4000_OEM_Manual_Mar84.pdf
adaptec/ACB-4000/400003-00A_ACB-4000A_Users_Manual_Oct85.pdf
adaptec/ACB-4000/ACB_4000_and_5000_Disk_Controllers_OEM_Manual_Preliminary_May83.pdf
adaptec/ACB-4520A/404903-00_ACB-4520A_SCSI_to_ESDI_Controller_Nov86.pdf
adaptec/ACB-4525/ACB4525Z_um.pdf
adaptec/ACB-5500/500504-00_ACB-5500_SCSI_to_ST506_Users_Manual_Oct85.pdf
adaptec/ACB-5580/500519-00_ACB-5580_SCSI_SMD_Ctlr_Oct85.pdf
xebec/Xebec_S1410/104524C_S1410Man_Aug83.pdf
xebec/Xebec_S1410/104478B_S1410A_Feb84.pdf
xebec/100052C_S1401Man.pdf
xebec/104688C_Xebec_S1420_General_Purpose_Disk_Controller_1985.pdf
dtc/DTC-510/DTC-510_Controller_Specification_Preliminary_Proms_WD11_Jun1981.pdf
dtc/DTC-520/DTC-520A_Controller_Specification_Preliminary_Jul82.pdf
dtc/DTC-5150/DTC-5150_Controller_Specifications_May83.pdf
westernDigital/WD100x/79-000004_WD1002-SHD_OEM_Manual_Aug1984.pdf
shugart/SA14xx/39016-0_SA1400_Controller_OEM_Manual_Jul80.pdf
shugart/SA14xx/39021_SA1403_OEM_May81.pdf
sms/omti_5x00/3001206_OMTI_5000_Series_Reference_Aug85.pdf
sms/omti_7x00/3001546_7x00_3500_Ref_Feb88.pdf
sms/omti_7x00/3001640_OMTI_7250_and_3100_Series_Reference_Manual_Apr88.pdf
emulex/MD2151003-E_MD21tech_Mar88.pdf
emulex/MD2351001-F_MD23tech_Jan89.pdf
emulex/MD2352501-E_SCSIpgRef_Mar88.pdf
components/ncr_symbios/scsi/ADP-47_SCSI_to_ESDI/ADP-47_ESDI_Disk_Controller_Jul87.pdf
cmd/CMD_CRD-5000_SCSI_RAID_Controller_Jun93.pdf
cmd/MAN-004000-000_Rev_1.3_CDI-4000_DSSI_to_SCSI_Adapter_Users_Manual_199304.pdf
amd/multibus/059910734rA_sasiWinchStorag.pdf
diab/Luxor/ABC1600/ABC1600-sasi-standard.pdf
components/fujitsu/_dataBooks/1989_SCSI_Product_Guide.pdf
sms/asic/OMTI_5080_SCSI_Multifunctional_Device_Sep85.pdf
components/cirrusLogic/_dataSheets/CL-SH350_Integrated_SCSI_Disk_Controller_199106.pdf
components/ncr_symbios/scsi/5380/SP-1051_NCR_5380-53C80_SCSI_Interface_Chip_Design_Manual_Mar86.pdf
components/ncr_symbios/scsi/5385/NCR_5385E_5386_SCSI_Protocol_Controller_Users_Guide_May85.pdf
components/ncr_symbios/scsi/53C400/NCR_53C400.pdf
components/ncr_symbios/scsi/53C90/53C90A-53C90B_Advanced_SCSI_Controller_1991.pdf
components/ncr_symbios/scsi/53C94/NCR_53C94_53C95_53C96_Data_Sheet_Feb90.pdf
components/ncr_symbios/scsi/53CF94/53CF94_96-2_Fast_SCSI_Controller_Data_Manual_Apr1993.pdf
components/ncr_symbios/scsi/53C700/53C700_SCSI_IO_Processor_Data_Manual_Nov1992.pdf
components/ncr_symbios/scsi/53C710/NCR_53C710_53C710-1_SCSI_IO_Processor_Data_Manual_Jun92.pdf
components/ncr_symbios/scsi/53C810/53C810_PCI-SCSI_IO_Processor_Data_Manual_May1993.pdf
components/westernDigital/WD33C93A_Data_Sheet_and_Application_Notes_Nov1990.pdf
components/westernDigital/_dataBooks/1993_SystemLogic_Imaging_Storage/24_WD33C93B.pdf
components/fujitsu/scsi/MB87030_Synchronous_Asynchronous_Protocol_Controller_Users_Manual_198605.pdf
components/fujitsu/scsi/SPC_Registers.pdf
adaptec/asic/AIC-6250_1988.pdf
adaptec/asic/AIC-6360_Data_Book.pdf
adaptec/asic/AIC-7770_Data_Book_510361-00A_199211.pdf
emulex/asic/ESP216_SCSI_Processor_Dec89.pdf
emulex/asic/FAS216_Fast_Architecture_SCSI_Chip_Jun91.pdf
components/amd/_dataSheets/1993_53c974_PCscsi.pdf
components/nec/_dataSheets/uPD72611_SCSI-2_Controller_Preliminary_Users_Manual_Feb91.pdf
components/sony/_dataSheets/cxd-1185AQ_SCSI_Controller.pdf
components/ti/scsi/SLLA035_Interface_Circuits_for_SCSI_199811.pdf
futureDomain/B01-118-S0709_Future_Domain_TMC-900_SCSI_Host_Interface_IC_Design_Manual_Apr87.pdf
apple/apda/SCSI_Development_Package_Version_1.0_1986.pdf
dec/vax/vms/5.3/AA-PAJ2A-TE_VMS_Version_5.3_SCSI_Device_Support_Manual_198910.pdf
dec/vax/ultrix-32/4.0_Jun90/AA-PN5HA-TE_Ultrix_4.2A_Ultrix_SCSI-CAM_Architecture_Jan1992.pdf
dec/osf/2.0/AA-PS3GB-TE_Writing_Device_Drivers_for_the_SCSI_CAM_Architecture_Interfaces_Feb94.pdf
dec/fieldService/DEC_Datadoc_FS_Notes_Issue_42_199505/16_SMALL_DEVICES_-_SCSI_DSSI_ST506.pdf
dec/qbus/RQZX1/EK-MPDP1-IN-0001_RQZX1_SCSI_Controller_Upgrade_and_Installation_Guide_199208.pdf
cmd/MAN-000220-00_Rev_2.8_CQD-220_223_SCSI_Host_Adapter_Users_Manual_199111.pdf
dilog/SQ739/2120-0209_SQ739_SCSI_MSCP_Disk_and_Tape_Controller_Oct91.pdf
cmsEnhancements/CMS_CQS-23T_Dual_Wide_QBus_SCSI_Tape_Host_Adapter_Technical_Manual_198908.pdf
cmd/CDU-720_Unibus_SCSI_Jul93.pdf
sun/sun2/Sun-2_SCSI/Sun-2_SCSI_Interface_Architectural_Specification.pdf
sun/sun2/2_50/Sun_VME_SCSI_RTC/Sun_SCSI_Programmers_Manual_19840404.pdf
sun/sun2/Sun-2_SCSI/Multibus_SCSI_Programming_Jul83.pdf
sun/sun2/diag/Sun_SCSI_Tape_Diagnostic_Sep85.pdf
sun/sun3/3E/800-8027-02_Sun-3_E_SCSI_Ethernet_Board_Hardware_Reference_Manual_Jun88.pdf
sun/sunos/4.1/800-3851-10A_Writing_Device_Drivers_199003.pdf
hp/9000_dio/98265-90010_SCSI_Technical_Reference_May88.pdf
hp/9000_hpux/1991-200x/199506_B3921-90008_SCSI_Driver_Porting_Guide_Ed2.pdf
hp/1000/A-series/12016-90001_HP_12016A_SCSI_Host_Bus_Adapter_Ref_Feb91.pdf
att/unix/System_V_386_Release_4/0-13-957556-1_UNIX_System_V_386_Release_4_Programmers_Guide_SCSI_Driver_Interface_1990.pdf
att/3b2/305-638_3B2_Computer_SCSI_Release_3_Release_Notes_1988.pdf
adaptec/pc/AHA-1540A/510397-00A_AHA-1540C_Series_ISA_SCSI_Technical_Reference_Manual_199304.pdf
adaptec/pc/AHA-1520/510171-00_AHA-1520_1522_PC_AT-to_SCSI_Users_Manual_199106.pdf
buslogic/3002593_PCI_VESA_EISA_ISA_SCSI_Tech_Ref_Jun94.pdf
motorola/VME/MVME147/147FW_d5_SCSI_Firmware.pdf
motorola/VME/MVME327/MVME327A_D1_VMEbus_to_SCSI_Adapter_and_MVME717_Transition_Module_Jul88.pdf
interphase/4210_Jaguar_SCSI/UG04210-000D_Interphase_4210_Jaguar_SCSI_System_Integration_Guide_Mar91.pdf
isi/vme/490022C_VME-SCSI_Host_Adapter_HW_Ref_Aug85.pdf
xylogics/721/166-721-001A_Xylogics_721_VME_SCSI_Users_Man_Jan90.pdf
ciprico/RF3570/21010331A_Rimfire_3570_SCSI_Host_Bus_Adapter_Users_Guide_Dec92.pdf
convergent/ngen/hardware/09-01077-01_SCSI_Upgrades_and_Expansions_Dec87.pdf
ti/990/disk/2540219B_990_SCSIGenDescr_sep88.pdf
ampro/A74027-A_AMPRO_SCSI_Utilities_Users_Manual_1987.pdf
sytron/Sytos_SCSI_Driver_Installation_199007.pdf
LIST
exit $fail
